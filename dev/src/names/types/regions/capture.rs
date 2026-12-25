use super::super::declarations::generics::Argument;
use super::super::terms::{Term, Terms};
use super::{
    BUDGET, Equivalence, Graph, HashMap, LIMIT, NonZeroU32, Predicate, Proof, Region,
    RegionCoercion, RegionFact, Result, Shape, Site, TypeId, TypedCrate, solve,
};

// Trace source regions that reach a closure result or a write into captured
// storage. The complete body proof still checks the constraints, including
// the provenance of each loan in the source CFG.
pub(in crate::names::types) struct OutputSources {
    proof: Proof,
    predecessors: solve::Predecessors,
    parameter_types: Option<HashMap<u32, TypeId>>,
    pending: Vec<(Term, Term, u8)>,
    work: usize,
}

impl OutputSources {
    pub(in crate::names::types) fn new(
        typed: &TypedCrate,
        (body, binders): (Site, u32),
        facts: &[RegionFact],
        predicates: &[(Site, Site, Predicate)],
        include_type_bounds: bool,
    ) -> Self {
        let mut proof = Proof {
            retain_static_sources: true,
            ..Proof::default()
        };
        proof.start(binders, 1, facts);
        proof.facts(typed, facts, body);
        for &(owner, site, predicate) in predicates {
            if owner == body
                && (matches!(
                    predicate,
                    Predicate::Region(..) | Predicate::Type(_, Region::Pending(_))
                ) || include_type_bounds && matches!(predicate, Predicate::Type(..)))
            {
                proof.predicate(typed, predicate, false, site);
            }
        }
        Self {
            proof,
            predecessors: solve::Predecessors::default(),
            parameter_types: None,
            pending: Vec::new(),
            work: LIMIT,
        }
    }

    pub(in crate::names::types) fn coercion(
        &mut self,
        typed: &TypedCrate,
        body: Site,
        site: Site,
        from: TypeId,
        to: TypeId,
        kind: RegionCoercion,
    ) {
        self.proof.convert(typed, from, to, kind, site, body);
    }

    pub(in crate::names::types) fn open_coercion(
        &mut self,
        crate_data: &TypedCrate,
        terms: &Terms,
        site: Site,
        from: Term,
        to: Term,
        kind: RegionCoercion,
    ) {
        use super::types::Variance;
        let types = &crate_data.types;
        // An open referent or sibling type argument can still leave known
        // region edges. By-value call inputs start covariant, like ordinary
        // conversions. Compose each field's declared variance below.
        if !matches!(kind, RegionCoercion::SameShape | RegionCoercion::CallInput)
            || !matches!(
                terms.shape(types, terms.find_root(to)),
                Some(Shape::Reference(..) | Shape::Aggregate(..) | Shape::Tuple(_))
            )
        {
            return;
        }
        self.pending.push((from, to, 1));
        while let Some((from, to, variance)) = self.pending.pop() {
            let (from, to) = (terms.find_root(from), terms.find_root(to));
            if variance == 0 || from == to {
                continue;
            }
            let Some(work) = self.work.checked_sub(1) else {
                self.proof.overflow = true;
                self.pending.clear();
                break;
            };
            self.work = work;
            if let (Some(from), Some(to)) = (from.concrete(), to.concrete()) {
                let variance = match variance {
                    1 => Variance::Covariant,
                    2 => Variance::Contravariant,
                    _ => Variance::Invariant,
                };
                self.proof
                    .compare_types(crate_data, from, to, site, (variance, None));
                continue;
            }
            match (terms.shape(types, from), terms.shape(types, to)) {
                (Some(Shape::Reference(_, l, a)), Some(Shape::Reference(mutable, r, b))) => {
                    self.open_region_pair(l, r, variance, site);
                    self.pending
                        .push((a, b, if mutable { 3 } else { variance }));
                }
                (
                    Some(Shape::Aggregate(owner, _, l, la)),
                    Some(Shape::Aggregate(other, _, r, ra)),
                ) if owner == other => {
                    let Some(nominal) = crate_data.contracts.nominals.get(&owner) else {
                        continue;
                    };
                    for ((&left, &right), &member) in types
                        .region_lists
                        .get(l)
                        .iter()
                        .zip(types.region_lists.get(r))
                        .zip(&nominal.variance)
                    {
                        self.open_region_pair(
                            left,
                            right,
                            super::nominals::compose(variance, member),
                            site,
                        );
                    }
                    for ((&left, &right), &member) in terms
                        .item_arguments(types, from, la)
                        .iter()
                        .zip(terms.item_arguments(types, to, ra))
                        .zip(&nominal.argument_variance)
                    {
                        if let (Argument::Type(left), Argument::Type(right)) = (left, right) {
                            self.pending.push((
                                left,
                                right,
                                super::nominals::compose(variance, member),
                            ));
                        }
                    }
                }
                (Some(Shape::Tuple(a)), Some(Shape::Tuple(b))) => {
                    let width = terms
                        .list_len(types, from, a)
                        .min(terms.list_len(types, to, b));
                    self.pending.extend((0..width).map(|index| {
                        (
                            terms.list_child(types, from, a, index),
                            terms.list_child(types, to, b, index),
                            variance,
                        )
                    }));
                }
                (
                    Some(Shape::Array(a, _) | Shape::Slice(a)),
                    Some(Shape::Array(b, _) | Shape::Slice(b)),
                ) => {
                    self.pending.push((a, b, variance));
                }
                _ => {}
            }
        }
    }

    fn open_region_pair(&mut self, left: Region, right: Region, variance: u8, site: Site) {
        if variance & 1 != 0 {
            self.proof.relate_regions(left, right, false, false, site);
        }
        if variance & 2 != 0 {
            self.proof.relate_regions(right, left, false, false, site);
        }
    }

    pub(in crate::names::types) fn index(&mut self) {
        self.predecessors
            .load(self.proof.nodes.len(), &self.proof.requirements);
    }

    pub(in crate::names::types) fn assume_input(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        site: Site,
    ) {
        self.proof.well_formed(typed, ty, true, site);
    }

    pub(in crate::names::types) fn require_region(
        &mut self,
        site: Site,
        origin: Region,
        target: Region,
    ) {
        self.proof
            .relate_regions(origin, target, false, false, site);
    }

    fn take_parameter_types(&mut self, typed: &TypedCrate) -> HashMap<u32, TypeId> {
        self.parameter_types.take().unwrap_or_else(|| {
            self.proof
                .type_parameters
                .iter()
                .filter_map(|(&def, &node)| {
                    let ty = typed.definitions[def.index()]?;
                    matches!(typed.types.get(ty), Shape::Parameter(id, _) if id == def)
                        .then_some((node, ty))
                })
                .collect()
        })
    }

    // A nested call can require an environment containing T to outlive
    // a contextual lifetime through one or more inference variables.
    // Stop at the next enclosing lifetime, whose own sources are checked
    // by its owner.
    pub(in crate::names::types) fn visit_contextual_parameters(
        &mut self,
        typed: &TypedCrate,
        inputs: std::ops::Range<u32>,
        mut parameter: impl FnMut(TypeId, Region),
    ) -> bool {
        if inputs.is_empty() || self.proof.type_parameters.is_empty() {
            return true;
        }
        let parameters = self.take_parameter_types(typed);
        let mut complete = true;
        for index in inputs {
            if !self.predecessors.has_incoming(index + 2) {
                continue;
            }
            let target = Region::Bound { depth: 0, index };
            if !self.visit_sources(
                target,
                |region| region == target || matches!(region, Region::Pending(_)),
                |node| {
                    if let Some(&ty) = parameters.get(&node) {
                        parameter(ty, target);
                    }
                },
            ) {
                complete = false;
                break;
            }
        }
        self.parameter_types = Some(parameters);
        complete
    }

    pub(in crate::names::types) fn visit_region_parameters(
        &mut self,
        typed: &TypedCrate,
        target: Region,
        mut parameter: impl FnMut(TypeId),
    ) -> bool {
        if self.proof.type_parameters.is_empty() {
            return true;
        }
        let parameters = self.take_parameter_types(typed);
        let complete = self.visit_sources(
            target,
            |region| region == target || matches!(region, Region::Pending(_)),
            |node| {
                if let Some(&ty) = parameters.get(&node) {
                    parameter(ty);
                }
            },
        );
        self.parameter_types = Some(parameters);
        complete
    }

    pub(in crate::names::types) fn visit_input_bounds(
        &mut self,
        typed: &TypedCrate,
        inputs: std::ops::Range<u32>,
        mut parameter: impl FnMut(TypeId, Region),
        mut visit: impl FnMut(Region, Region, Region) -> bool,
    ) -> bool {
        if self.proof.overflow {
            return false;
        }
        if self.proof.assumptions.is_empty() {
            return true;
        }
        let first = inputs.start + 2;
        let parameters = self.take_parameter_types(typed);
        let mut implied = crate::fasthash::HashSet::default();
        let mut premises = solve::Predecessors::default();
        premises.load(self.proof.nodes.len(), &self.proof.assumptions);
        let mut complete = true;
        for target in inputs.map(|slot| slot + 2) {
            if !self.predecessors.has_incoming(target) || !premises.has_incoming(target) {
                continue;
            }
            implied.clear();
            let mut upper_bound = None;
            let mut ambiguous = false;
            if premises
                .visit_while(target, &self.proof.assumptions, |node| {
                    if (2..first).contains(&node) {
                        ambiguous |= upper_bound.replace(node).is_some();
                        return false;
                    }
                    if parameters.contains_key(&node) {
                        implied.insert(node);
                    }
                    node != 0
                })
                .is_err()
            {
                complete = false;
                break;
            }
            if let Some(upper_bound) = upper_bound.filter(|_| !ambiguous) {
                let bound = |node| Region::Bound {
                    depth: 0,
                    index: node - 2,
                };
                let (formal, upper) = (bound(target), bound(upper_bound));
                if !self.visit_sources(
                    formal,
                    |region| visit(formal, upper, region),
                    |node| {
                        // A generic parameter used across the entire input
                        // lifetime must outlive its caller-selected upper bound.
                        // Input formation can already imply this local debt.
                        if let Some(&ty) = parameters.get(&node)
                            && !implied.contains(&node)
                        {
                            parameter(ty, upper);
                        }
                    },
                ) {
                    complete = false;
                    break;
                }
            }
        }
        self.parameter_types = Some(parameters);
        complete
    }

    pub(in crate::names::types) fn provenance(
        &mut self,
        site: Site,
        origin: Region,
        borrow: Region,
    ) {
        self.proof.provenance(Some(origin), borrow, site);
    }

    pub(in crate::names::types) fn visit_enclosing_targets(
        &mut self,
        mut visit: impl FnMut(&mut Self, Region) -> Result<()>,
    ) -> Result<()> {
        if self.predecessors.has_incoming(0) {
            visit(self, Region::Static)?;
        }
        for index in 0..self.proof.universals {
            if self.predecessors.has_incoming(index + 2) {
                visit(self, Region::Bound { depth: 0, index })?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn visit(
        &mut self,
        target: Region,
        mut visit: impl FnMut(Region),
    ) -> bool {
        self.visit_while(target, |region| {
            visit(region);
            true
        })
    }

    pub(in crate::names::types) fn visit_while(
        &mut self,
        target: Region,
        expand: impl FnMut(Region) -> bool,
    ) -> bool {
        self.visit_sources(target, expand, |_| {})
    }

    fn visit_sources(
        &mut self,
        target: Region,
        mut expand: impl FnMut(Region) -> bool,
        mut rigid: impl FnMut(u32),
    ) -> bool {
        let Some(target) = self.proof.resolve(target) else {
            return true;
        };
        let binders = self.proof.universals;
        let variables = self.proof.variables;
        !self.proof.overflow
            && self
                .predecessors
                .visit_while(target, &self.proof.requirements, |node| {
                    if node == 0 {
                        expand(Region::Static)
                    } else if (2..binders + 2).contains(&node) {
                        expand(Region::Bound {
                            depth: 0,
                            index: node - 2,
                        })
                    } else if (binders + 2..binders + variables + 2).contains(&node) {
                        NonZeroU32::new(node - binders - 1)
                            .is_some_and(|slot| expand(Region::Pending(slot)))
                    } else {
                        rigid(node);
                        true
                    }
                })
                .is_ok()
    }
}

pub(in crate::names::types) fn shorter_region(
    premises: &[(Site, Predicate)],
    region: Region,
    captured: impl Iterator<Item = Region>,
) -> Option<Region> {
    let mut edges = HashMap::<Region, Vec<Region>>::default();
    for &(_, premise) in premises {
        if let Predicate::Region(longer, shorter) = premise {
            edges.entry(longer).or_default().push(shorter);
        }
    }
    let mut pending = vec![region];
    let mut reachable = crate::fasthash::HashSet::from_iter([region]);
    while let Some(longer) = pending.pop() {
        for &shorter in edges.get(&longer).into_iter().flatten() {
            if reachable.insert(shorter) {
                pending.push(shorter);
            }
        }
    }
    if reachable.contains(&Region::Static) {
        return Some(Region::Static);
    }
    let mut choices = captured.filter(|region| reachable.contains(region));
    let choice = choices.next()?;
    choices.next().is_none().then_some(choice)
}

use super::super::store::{List, OpaqueId};
#[derive(Default)]
pub(in crate::names::types) struct CaptureProof {
    solver: solve::CaptureSolver,
    names: Vec<u32>,
    members: Vec<solve::Member>,
    sources: Vec<Site>,
    selected: Vec<u32>,
    regions: Vec<Region>,
}

pub(in crate::names::types) struct Pending {
    pub(in crate::names::types) id: OpaqueId,
    pub(in crate::names::types) hidden: TypeId,
    pub(in crate::names::types) captures: List,
    pub(in crate::names::types) source: Site,
    pub(in crate::names::types) regions: Vec<Region>,
}

impl Proof {
    pub(in crate::names::types) fn choose_opaque_captures<'a>(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        captures: &[Pending],
        work: &'a mut CaptureProof,
    ) -> Result<&'a [Region]> {
        if self.overflow {
            return Err(graph.type_diagnostic(captures[0].source, BUDGET));
        }
        work.names.clear();
        work.members.clear();
        work.sources.clear();
        work.regions.clear();
        for capture in captures {
            let first = work.names.len();
            work.names.push(0);
            work.names.extend(
                typed
                    .types
                    .region_lists
                    .get(capture.captures)
                    .iter()
                    .filter_map(|&region| self.resolve(region)),
            );
            let range = first..work.names.len();
            for &region in &capture.regions {
                let Some(region) = self.resolve(region) else {
                    return Err(graph.type_diagnostic(capture.source, MESSAGE));
                };
                work.members.push(solve::Member {
                    region,
                    choices: range.clone(),
                });
                work.sources.push(capture.source);
            }
        }
        work.solver
            .choose(
                &self.nodes,
                &self.assumptions,
                &self.requirements,
                &work.members,
                &work.names,
                &mut work.selected,
            )
            .map_err(|failure| match failure {
                solve::CaptureFailure::NoChoice(index) => {
                    graph.type_diagnostic(work.sources[index], MESSAGE)
                }
                solve::CaptureFailure::Invariant(reason) => {
                    crate::names::Error::internal(reason).into()
                }
                solve::CaptureFailure::Budget => graph.type_diagnostic(captures[0].source, BUDGET),
            })?;
        for ((slot, &chosen), &source) in work.members.iter().zip(&work.selected).zip(&work.sources)
        {
            self.require(slot.region, chosen, source);
            self.require(chosen, slot.region, source);
            work.regions.push(if chosen == 0 {
                Region::Static
            } else {
                Region::Bound {
                    depth: 0,
                    index: chosen - 2,
                }
            });
        }
        Ok(&work.regions)
    }
}

pub(super) const MESSAGE: &str = "hidden lifetime has no unique permitted choice";

// Find lexical names for storage inferred by a nested closure. An index
// carried by a nominal can identify its receiver's lifetime through a
// coercion and several local variables. A one-way bound is insufficient.
pub(in crate::names::types) fn storage_anchors(
    typed: &TypedCrate,
    body: Site,
    binders: u32,
    facts: &[RegionFact],
) -> HashMap<Region, u32> {
    let facts: Vec<_> = facts.iter().copied().filter(|f| f.body() == body).collect();
    let mut proof = Proof::default();
    proof.start(binders, 1, &facts);
    proof.facts(typed, &facts, body);
    let mut result = HashMap::default();
    if proof.overflow {
        return result;
    }
    let mut classes = Equivalence::default();
    proof.runtime_equivalence(&mut classes);
    let roots = classes.representatives();
    let mut names = HashMap::default();
    for slot in 0..binders {
        names.entry(roots[slot as usize + 2]).or_insert(slot);
    }
    for fact in facts {
        let (key, local) = match fact {
            RegionFact::ClosureArgument { shared, local, .. } => {
                (Region::Pending(shared), RegionFact::unpack_region(local))
            }
            RegionFact::Variable { region, .. } => (region, region),
            _ => continue,
        };
        if let Some(node) = proof.resolve(local)
            && let Some(&slot) = names.get(&roots[node as usize])
        {
            result.insert(key, slot);
        }
    }
    result
}
