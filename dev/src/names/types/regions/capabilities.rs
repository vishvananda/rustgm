use super::quantified::Instantiation;
use super::{
    BUDGET, Capability, CapabilityCause, Checker, DefId, Graph, HashMap, LIMIT, Node, Predicate,
    Proof, Region, RegionCoercion, RegionFact, Result, Shape, Site, TypeId, TypedCrate, Types,
    store,
};
use crate::fasthash::HashSet;
use crate::names::types::aggregates::Aggregates;
use crate::names::types::terms::{Failure, Relation, Terms};

type QuantifiedCapabilities = HashMap<AssumptionKey, Vec<(TypeId, Capability, u32)>>;

#[derive(Default)]
pub(super) struct Capabilities {
    assumptions: Vec<(TypeId, Capability)>,
    quantified: Option<Box<QuantifiedCapabilities>>,
    requirements: Vec<(TypeId, Capability, Site, CapabilityCause)>,
}

impl Capabilities {
    pub(super) fn is_empty(&self) -> bool {
        self.assumptions.is_empty()
            && self
                .quantified
                .as_ref()
                .is_none_or(|premises| premises.is_empty())
            && self.requirements.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.assumptions.clear();
        if let Some(quantified) = &mut self.quantified {
            quantified.clear();
        }
        self.requirements.clear();
    }

    pub(super) fn record_quantified(
        &mut self,
        types: &Types,
        ty: TypeId,
        capability: Capability,
        count: u32,
    ) {
        if types.has_regions(ty) {
            self.quantified
                .get_or_insert_with(Box::default)
                .entry(AssumptionKey::new(types, ty))
                .or_default()
                .push((ty, capability, count));
        } else {
            self.assumptions.push((ty, capability));
        }
    }

    pub(super) fn record(
        &mut self,
        ty: TypeId,
        capability: Capability,
        source: Site,
        assumption: bool,
        cause: CapabilityCause,
    ) {
        if assumption {
            self.assumptions.push((ty, capability));
        } else {
            self.requirements.push((ty, capability, source, cause));
        }
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn signature_assumes_sized(
        &self,
        def: DefId,
        signature: TypeId,
    ) -> bool {
        let Some(requirements) = self.contracts.signatures.get(&def) else {
            return false;
        };
        let Shape::Function {
            parameters, result, ..
        } = self.types.get(signature)
        else {
            unreachable!();
        };
        self.types.lists.get(parameters).iter().copied().chain([result]).all(|ty| {
            self.types.sized(ty) || requirements.predicates.iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::Capability(subject, Capability::Sized, _) if subject == ty)
            })
        })
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn check_inspected_capabilities(
        &self,
        body: Site,
        def: DefId,
        signature: Option<TypeId>,
        (first_use, first_fact): (usize, usize),
        scratch: &mut Option<Box<Proof>>,
    ) -> Result<()> {
        let typed = &self.typed;
        let mut requirements = typed.contracts.uses[first_use..]
            .iter()
            .filter_map(|&(root, site, predicate)| match predicate {
                Predicate::Capability(ty, capability, CapabilityCause::Argument)
                    if self.listing.types
                        && root == body
                        && !capability.holds(&typed.types, ty) =>
                {
                    Some((site, predicate))
                }
                Predicate::Capability(
                    ty,
                    capability,
                    CapabilityCause::NominalArgument
                    | CapabilityCause::GenericTypeArgument
                    | CapabilityCause::QuantifiedStorage
                    | CapabilityCause::ValueNominalArgument
                    | CapabilityCause::OpaqueMethodArgument
                    | CapabilityCause::OpaqueResult,
                ) if root == body && !capability.holds(&typed.types, ty) => Some((site, predicate)),
                _ => None,
            })
            .peekable();
        if requirements.peek().is_none() {
            return Ok(());
        }
        let universals = typed
            .contracts
            .body_universals
            .get(&def)
            .or_else(|| typed.contracts.arities.get(&def))
            .copied()
            .unwrap_or_else(|| match signature.map(|ty| typed.types.get(ty)) {
                Some(Shape::Function { binders, .. }) => binders,
                _ => 0,
            });
        let facts = &typed.regions[first_fact..];
        let proof = scratch.get_or_insert_with(Box::default);
        proof.forget_type_summaries();
        proof.start(universals, 0, facts);
        if let Some(signature) = signature {
            proof.signature(typed, signature, def, body);
        } else if let Some(owner) = typed.traits.constant_environment(def) {
            for &(site, predicate) in self.owner_predicates(owner) {
                proof.predicate(typed, predicate, true, site);
            }
        }
        for (site, predicate) in requirements {
            proof.predicate(typed, predicate, false, site);
        }
        proof.facts(typed, facts, body);
        proof.capability_check(typed, self.graph, body, [], Mode::Inspection)?;
        Ok(())
    }

    pub(in crate::names::types) fn trait_signature_sized(
        &mut self,
        owner: DefId,
        source: Site,
        signature: TypeId,
        sized_io: bool,
    ) -> Result<bool> {
        let mut assumptions = super::super::declarations::traits::Assumptions::default();
        assumptions.extend(self, owner, source)?;
        if self.typed.types.contains_projection(signature) {
            assumptions.extend_projection_contracts(self, source, signature)?;
        }
        let known_sized: HashSet<_> = assumptions
            .implied
            .iter()
            .filter_map(|&(_, predicate)| {
                if let Predicate::Capability(ty, capability, _) = predicate
                    && capability.implies(Capability::Sized)
                {
                    Some(ty)
                } else {
                    None
                }
            })
            .collect();
        let types = &self.typed.types;
        let Shape::Function {
            parameters, result, ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        let nested = self.captured_sized_results(parameters, result, &known_sized);
        let types = &self.typed.types;
        let work = types
            .lists
            .get(parameters)
            .iter()
            .copied()
            .chain([result])
            .map(|ty| (ty, sized_io));
        Ok(self.typed.storage_with_binders(work, |ty, depth| {
            if depth == 0 || !types.has_regions(ty) {
                known_sized.contains(&ty)
            } else {
                nested.contains(&(ty, depth))
            }
        }))
    }

    fn captured_sized_results(
        &mut self,
        parameters: store::List,
        result: TypeId,
        known: &HashSet<TypeId>,
    ) -> HashSet<(TypeId, u32)> {
        use crate::names::types::declarations::generics::{
            NominalApplications, rebase_callable_types,
        };

        let mut found = HashSet::default();
        let types = &mut self.typed.types;
        if !known.iter().any(|&ty| types.has_regions(ty)) {
            return found;
        }
        let mut walker = NominalApplications::default();
        walker.start(types.lists.get(parameters).iter().copied().chain([result]));
        let mut substitute = super::substitute::Substituter::default();
        let mark = types.checkpoint();
        // Bring only outer captures back to the declaration. A lifetime
        // introduced by the pointer itself has no premise in that scope.
        while let Some((ty, depth)) = walker.next_projection(types) {
            if depth > 0
                && types.has_regions(ty)
                && let Some([outer]) = rebase_callable_types(types, &mut substitute, [ty], depth)
                && known.contains(&outer)
            {
                found.insert((ty, depth));
            }
        }
        types.rewind(mark);
        found
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn storage_formation(
        &self,
        roots: impl IntoIterator<Item = (TypeId, bool)>,
        is_assumed_sized: impl Fn(TypeId) -> bool,
    ) -> bool {
        self.storage_with_binders(roots, |ty, _| is_assumed_sized(ty))
    }

    fn storage_with_binders(
        &self,
        roots: impl IntoIterator<Item = (TypeId, bool)>,
        is_assumed_sized: impl Fn(TypeId, u32) -> bool,
    ) -> bool {
        let types = &self.types;
        let mut work: Vec<_> = roots
            .into_iter()
            .map(|(ty, sized)| (ty, sized, 0))
            .collect();
        let mut seen = HashSet::default();
        while let Some((ty, sized, scope)) = work.pop() {
            if (types.well_formed(ty) && (!sized || types.sized(ty) || is_assumed_sized(ty, scope)))
                || !seen.insert((ty, sized, scope))
            {
                continue;
            }
            match types.get(ty) {
                Shape::Tuple(fields) => {
                    if let Some((&last, prefix)) = types.lists.get(fields).split_last() {
                        work.push((last, sized, scope));
                        work.extend(prefix.iter().map(|&field| (field, true, scope)));
                    }
                }
                Shape::Array(element, _) | Shape::DependentArray(element, _) => {
                    work.push((element, true, scope));
                }
                Shape::Slice(element) if !sized => work.push((element, true, scope)),
                Shape::Pointer(_, referent) | Shape::Reference(_, _, referent) => {
                    work.push((referent, false, scope));
                }
                Shape::Aggregate(_, nominal, lifetimes, _) if sized => {
                    let deferred = scope != 0 && self.aggregates.nominals[nominal as usize].projected_fields
                        && types.region_lists.get(lifetimes).iter().any(|region| {
                            matches!(region, Region::Bound { depth, .. } if *depth < scope)
                        });
                    if !deferred {
                        let Some(tail) = self.aggregates.struct_tail(nominal) else {
                            return false;
                        };
                        work.push((self.aggregates.field_type(ty, tail), true, scope));
                    }
                }
                Shape::Function {
                    parameters, result, ..
                } => {
                    let scope = scope + 1;
                    work.push((result, false, scope));
                    work.extend(
                        types
                            .lists
                            .get(parameters)
                            .iter()
                            .map(|&param| (param, false, scope)),
                    );
                }
                _ => return false,
            }
        }
        true
    }
}

impl Proof {
    pub(in crate::names::types) fn unconditional_capabilities_hold(&self, types: &Types) -> bool {
        self.capabilities
            .requirements
            .iter()
            .all(|&(ty, capability, ..)| capability.holds(types, ty))
    }

    pub(super) fn infer_nominal_capability_regions(
        &mut self,
        crate_data: &TypedCrate,
        facts: &[RegionFact],
    ) {
        let types = &crate_data.types;
        let Capabilities {
            assumptions,
            requirements,
            ..
        } = &self.capabilities;
        if assumptions.is_empty() || facts.is_empty() {
            return;
        }
        let relevant = |ty, capability: Capability, cause| {
            matches!(
                cause,
                CapabilityCause::NominalArgument | CapabilityCause::ValueNominalArgument
            ) && types.has_regions(ty)
                && !capability.holds(types, ty)
        };
        let mut operands: HashMap<TypeId, (TypeId, bool)> = requirements
            .iter()
            .filter(|&&(ty, capability, _, cause)| relevant(ty, capability, cause))
            .map(|&(ty, ..)| (ty, (ty, false)))
            .collect();
        if operands.is_empty() {
            return;
        }
        for &fact in facts {
            if let RegionFact::Coercion {
                actual,
                expected,
                kind: RegionCoercion::SameShape,
                ..
            } = fact
                && actual != expected
                && let Some((operand, multiple)) = operands.get_mut(&expected)
            {
                // A single input identity can supply its scoped capability.
                // Different inputs must establish the capability by the
                // ordinary proof of the complete application.
                *multiple |= *operand != expected && *operand != actual;
                *operand = actual;
            }
        }
        let mut check = Check::new(self, types, Mode::Body);
        let mut equations = Vec::new();
        let mut assumed = Vec::new();
        let mut pending = Vec::new();
        let mut seen = HashSet::default();
        for &(ty, capability, site, cause) in requirements {
            let Some(&(operand, false)) = operands.get(&ty) else {
                continue;
            };
            if !relevant(ty, capability, cause)
                || !seen.insert((ty, capability))
                || check.holds(ty, capability, &crate_data.aggregates) != Some(false)
            {
                continue;
            }
            equations.clear();
            let selected = if operand == ty {
                // A nested constructor can supply the inferred nominal
                // type directly without generating a distinct coercion.
                check.infer_assumption(ty, capability, &mut assumed, &mut equations) == Some(true)
            } else {
                check.holds(operand, capability, &crate_data.aggregates) == Some(true)
                    && check.same_type(operand, ty, Some(&mut equations)) == Some(true)
            };
            if selected {
                equations.sort_unstable();
                equations.dedup();
                pending.extend(equations.iter().map(|&(a, b)| (a, b, site)));
            }
        }
        for (a, b, site) in pending {
            // The region solver validates these requirements together with
            // the operand coercions and all other obligations of the body.
            self.require(a, b, site);
            self.require(b, a, site);
        }
    }

    pub(in crate::names::types) fn prove_capabilities(
        &self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
        moves: impl IntoIterator<Item = TypeId>,
    ) -> Result<HashSet<TypeId>> {
        self.capability_check(typed, graph, source, moves, Mode::Body)
    }

    pub(in crate::names::types) fn prove_header_capabilities(
        &self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
    ) -> Result<()> {
        self.capability_check(typed, graph, source, [], Mode::Header)
            .map(|_| ())
    }

    fn capability_check(
        &self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
        moves: impl IntoIterator<Item = TypeId>,
        mode: Mode,
    ) -> Result<HashSet<TypeId>> {
        let Capabilities {
            assumptions,
            requirements,
            quantified,
        } = &self.capabilities;
        let has_quantified = quantified
            .as_ref()
            .is_some_and(|quantified| !quantified.is_empty());
        if assumptions.is_empty() && !has_quantified && mode != Mode::Header {
            if let Some(&(_, capability, site, cause)) = requirements.first() {
                return Err(graph.type_diagnostic(site, cause.diagnostic(capability)));
            }
            return Ok(HashSet::default());
        }
        let mut check = Check::new(self, &typed.types, mode);
        for &(ty, capability, site, cause) in requirements {
            match check.holds(ty, capability, &typed.aggregates) {
                Some(true) => {}
                Some(false) => {
                    return Err(graph.type_diagnostic(site, cause.diagnostic(capability)));
                }
                None => return Err(graph.type_diagnostic(site, BUDGET)),
            }
        }
        let mut copies = HashSet::default();
        let mut checked = HashSet::default();
        if has_quantified
            || assumptions
                .iter()
                .any(|(_, capability)| *capability == Capability::Copy)
        {
            for ty in moves {
                if checked.insert(ty)
                    && check
                        .holds(ty, Capability::Copy, &typed.aggregates)
                        .ok_or_else(|| graph.type_diagnostic(source, BUDGET))?
                {
                    copies.insert(ty);
                }
            }
        }
        Ok(copies)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Body,
    Header,
    Inspection,
}

struct Check<'a> {
    proof: &'a Proof,
    types: &'a Types,
    budget: usize,
    subjects: Vec<TypeId>,
    expanded_copy: HashSet<TypeId>,
    pairs: Vec<(TypeId, TypeId, u32)>,
    compared: HashSet<(TypeId, TypeId, u32)>,
    indexed_assumptions: Option<Vec<(AssumptionKey, usize)>>,
    equivalent_regions: Option<Vec<u32>>,
    quantified_scratch: Option<Box<(Terms, Instantiation)>>,
    mode: Mode,
}

impl<'a> Check<'a> {
    fn new(proof: &'a Proof, types: &'a Types, mode: Mode) -> Self {
        Self {
            proof,
            types,
            budget: LIMIT,
            subjects: Vec::new(),
            expanded_copy: HashSet::default(),
            pairs: Vec::new(),
            compared: HashSet::default(),
            indexed_assumptions: None,
            equivalent_regions: None,
            quantified_scratch: None,
            mode,
        }
    }

    fn spend(&mut self) -> Option<()> {
        self.budget = self.budget.checked_sub(1)?;
        Some(())
    }

    fn holds(&mut self, ty: TypeId, required: Capability, aggregates: &Aggregates) -> Option<bool> {
        self.subjects.clear();
        self.expanded_copy.clear();
        let mut root = Some(ty);
        while let Some(ty) = root.take().or_else(|| self.subjects.pop()) {
            self.spend()?;
            let shape = self.types.get(ty);
            let depends_on_header = self.mode == Mode::Header
                && self.types.has_parameters(ty)
                && (matches!(
                    shape,
                    Shape::Parameter(..)
                        | Shape::Tuple(_)
                        | Shape::Array(..)
                        | Shape::DependentArray(..)
                ) || required != Capability::Sized && matches!(shape, Shape::Aggregate(..)));
            if (!depends_on_header && required.holds(self.types, ty))
                || self.assumed(ty, required)?
            {
                continue;
            }
            match shape {
                Shape::Tuple(fields) => self.subjects.extend(self.types.lists.get(fields)),
                Shape::Array(element, _) | Shape::DependentArray(element, _)
                    if required != Capability::Sized =>
                {
                    self.subjects.push(element);
                }
                Shape::Aggregate(_, nominal, ..)
                    if required == Capability::Sized && self.types.well_formed(ty) =>
                {
                    let Some(tail) = aggregates.struct_tail(nominal) else {
                        return Some(false);
                    };
                    self.subjects.push(aggregates.field_type(ty, tail));
                }
                Shape::Aggregate(..) if required == Capability::Copy => {
                    let Some(inputs) = aggregates.copy_inputs(self.types, ty) else {
                        return Some(false);
                    };
                    if self.expanded_copy.insert(ty) {
                        self.subjects.extend(inputs);
                    }
                }
                _ => return Some(false),
            }
        }
        Some(true)
    }

    fn assumed(&mut self, ty: TypeId, required: Capability) -> Option<bool> {
        for index in self.assumption_range(ty) {
            self.spend()?;
            let (subject, assumption) = self.assumption(index);
            if assumption.implies(required) && self.same_type(subject, ty, None)? {
                return Some(true);
            }
        }
        self.quantified_assumption(ty, required)
    }

    fn quantified_assumption(&mut self, ty: TypeId, required: Capability) -> Option<bool> {
        let Some(assumptions) = self
            .proof
            .capabilities
            .quantified
            .as_ref()
            .and_then(|bounds| bounds.get(&AssumptionKey::new(self.types, ty)))
        else {
            return Some(false);
        };
        let mut scratch = self.quantified_scratch.take().unwrap_or_default();
        let mut proven = Some(false);
        for &(pattern, cap, count) in assumptions {
            self.spend()?;
            if !cap.implies(required) {
                continue;
            }
            let (terms, slots) = scratch.as_mut();
            match terms.relate(
                self.types,
                pattern.into(),
                ty.into(),
                Relation::TraitHeader,
                true,
            ) {
                Ok(()) => {}
                Err(Failure::Budget) => {
                    proven = None;
                    break;
                }
                Err(_) => continue,
            }
            slots.reset(count);
            if terms
                .region_pairs
                .iter()
                .all(|&(left, right)| self.same_region(slots.bind(left, right), right, 0, None))
            {
                proven = Some(true);
                break;
            }
        }
        self.quantified_scratch = Some(scratch);
        proven
    }

    fn infer_assumption(
        &mut self,
        ty: TypeId,
        required: Capability,
        scratch: &mut Vec<(u32, u32)>,
        selected: &mut Vec<(u32, u32)>,
    ) -> Option<bool> {
        for index in self.assumption_range(ty) {
            self.spend()?;
            let (subject, assumption) = self.assumption(index);
            scratch.clear();
            if !assumption.implies(required) || !self.same_type(subject, ty, Some(scratch))? {
                continue;
            }
            scratch.sort_unstable();
            scratch.dedup();
            if selected.is_empty() {
                selected.clone_from(scratch);
            } else if selected != scratch {
                // Separate premises can license the same type only if
                // they give the inferred regions the same equations.
                return Some(false);
            }
        }
        Some(!selected.is_empty())
    }

    fn assumption_range(&mut self, ty: TypeId) -> std::ops::Range<usize> {
        let assumptions = &self.proof.capabilities.assumptions;
        if assumptions.len() < 16 {
            return 0..assumptions.len();
        }
        let index = self.indexed_assumptions.get_or_insert_with(|| {
            let mut index: Vec<_> = assumptions
                .iter()
                .enumerate()
                .map(|(index, &(subject, _))| (AssumptionKey::new(self.types, subject), index))
                .collect();
            index.sort_unstable();
            index
        });
        let key = AssumptionKey::new(self.types, ty);
        let start = index.partition_point(|&(candidate, _)| candidate < key);
        let end = start + index[start..].partition_point(|&(candidate, _)| candidate == key);
        start..end
    }

    fn assumption(&self, index: usize) -> (TypeId, Capability) {
        let index = self
            .indexed_assumptions
            .as_ref()
            .map_or(index, |entries| entries[index].1);
        self.proof.capabilities.assumptions[index]
    }

    fn same_type(
        &mut self,
        a: TypeId,
        b: TypeId,
        mut equations: Option<&mut Vec<(u32, u32)>>,
    ) -> Option<bool> {
        if a == b {
            return Some(true);
        }
        self.pairs.clear();
        self.compared.clear();
        self.pairs.push((a, b, 0));
        while let Some((a, b, depth)) = self.pairs.pop() {
            self.spend()?;
            if a == b || !self.compared.insert((a, b, depth)) {
                continue;
            }
            let same = match (self.types.get(a), self.types.get(b)) {
                (Shape::Reference(am, ar, a), Shape::Reference(bm, br, b)) if am == bm => {
                    self.pairs.push((a, b, depth));
                    self.same_region(ar, br, depth, equations.as_deref_mut())
                }
                (Shape::Pointer(am, a), Shape::Pointer(bm, b)) if am == bm => {
                    self.pairs.push((a, b, depth));
                    true
                }
                (Shape::Array(a, al), Shape::Array(b, bl)) if al == bl => {
                    self.pairs.push((a, b, depth));
                    true
                }
                (Shape::DependentArray(a, al), Shape::DependentArray(b, bl)) if al == bl => {
                    self.pairs.push((a, b, depth));
                    true
                }
                (Shape::Pattern(a, ap), Shape::Pattern(b, bp)) if ap == bp => {
                    self.pairs.push((a, b, depth));
                    true
                }
                (Shape::Slice(a), Shape::Slice(b)) => {
                    self.pairs.push((a, b, depth));
                    true
                }
                (Shape::Tuple(a), Shape::Tuple(b)) => self.compare_list(a, b, depth),
                (
                    Shape::Function {
                        binders: ab,
                        parameters: ap,
                        result: a,
                        unsafe_: au,
                        abi: aa,
                        variadic: av,
                    },
                    Shape::Function {
                        binders: bb,
                        parameters: bp,
                        result: b,
                        unsafe_: bu,
                        abi: ba,
                        variadic: bv,
                    },
                ) if ab == bb && au == bu && aa == ba && av == bv => {
                    self.pairs.push((a, b, depth + 1));
                    self.compare_list(ap, bp, depth + 1)
                }
                (Shape::Aggregate(a, ai, ar, aa), Shape::Aggregate(b, bi, br, ba))
                    if a == b && ai == bi =>
                {
                    use super::super::declarations::generics::Argument;

                    let left = self.types.region_lists.get(ar);
                    let right = self.types.region_lists.get(br);
                    if left.len() != right.len() {
                        return Some(false);
                    }
                    for (&a, &b) in left.iter().zip(right) {
                        if !self.same_region(a, b, depth, equations.as_deref_mut()) {
                            return Some(false);
                        }
                    }

                    let a = self.types.arguments.get(aa);
                    let b = self.types.arguments.get(ba);
                    a.len() == b.len()
                        && a.iter().zip(b).all(|(&a, &b)| match (a, b) {
                            (Argument::Type(a), Argument::Type(b)) => {
                                let (Some(left), Some(right)) = (a.concrete(), b.concrete()) else {
                                    return false;
                                };
                                self.pairs.push((left, right, depth));
                                true
                            }
                            _ => a == b,
                        })
                }
                _ => false,
            };
            if !same {
                return Some(false);
            }
        }
        Some(true)
    }

    fn compare_list(&mut self, a: store::List, b: store::List, depth: u32) -> bool {
        let a = self.types.lists.get(a);
        let b = self.types.lists.get(b);
        if a.len() != b.len() {
            return false;
        }
        self.pairs.extend(
            a.iter()
                .copied()
                .zip(b.iter().copied())
                .map(|(a, b)| (a, b, depth)),
        );
        true
    }

    fn same_region(
        &mut self,
        a: Region,
        b: Region,
        depth: u32,
        equations: Option<&mut Vec<(u32, u32)>>,
    ) -> bool {
        if a == b {
            return true;
        }
        let resolve = |region| {
            let region = match region {
                Region::Bound {
                    depth: bound,
                    index,
                } if bound >= depth => Region::Bound {
                    depth: bound - depth,
                    index,
                },
                Region::Bound { .. } => return None,
                region => region,
            };
            self.proof.resolve(region)
        };
        let Some((a, b)) = resolve(a).zip(resolve(b)) else {
            return false;
        };
        if self.mode == Mode::Inspection
            && [a, b]
                .iter()
                .any(|&id| matches!(self.proof.nodes[id as usize], Node::Variable(0)))
        {
            // The shape can satisfy the premise if body region inference
            // can equate these lifetimes. Executable checking still proves
            // the full requirements and their lifetime relations.
            return true;
        }
        let components = self.equivalent_regions.get_or_insert_with(|| {
            super::solve::equivalent_regions(
                self.proof.nodes.len(),
                &self.proof.assumptions,
                &self.proof.requirements,
            )
        });
        if components[a as usize] == components[b as usize] {
            return true;
        }
        if let Some(equations) = equations
            && matches!(self.proof.nodes[b as usize], Node::Variable(0))
        {
            equations.push((a.min(b), a.max(b)));
            return true;
        }
        false
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum AssumptionKey {
    Exact(usize),
    Nominal(DefId, Option<store::List>),
    Structural,
}

impl AssumptionKey {
    fn new(types: &Types, ty: TypeId) -> Self {
        if !types.has_regions(ty) {
            return Self::Exact(ty.index());
        }
        if let Shape::Aggregate(def, _, _, args) = types.get(ty) {
            let exact = types.arguments.get(args).iter().all(|arg| {
                !matches!(arg, super::super::declarations::generics::Argument::Type(ty)
                    if ty.concrete().is_none_or(|arg| types.has_regions(arg)))
            });
            return Self::Nominal(def, exact.then_some(args));
        }
        Self::Structural
    }
}
