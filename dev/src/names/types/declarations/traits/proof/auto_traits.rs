use super::{
    Application, Argument, Assumptions, Checker, ConstArgument, DefId, Evidence, Goal, HashMap,
    HashSet, Head, List, Missing, Outcome, Region, Result, Shape, Site, Substitute, Terms,
    TraitProof, TypeId, TypedCrate, Types, regions,
};
use crate::names::external::AutoMarker;
use crate::names::types::{declarations::opaque::HiddenSubstitution, store::OpaqueId};

#[derive(Default)]
pub(in crate::names::types::declarations::traits) struct StructuralProofs {
    stable_types: usize,
    proven: HashSet<(AutoTrait, TypeId)>,
    explicit: HashSet<(DefId, AutoTraitHead)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct AutoTrait(u32);

enum Obligation {
    Prove(AutoTrait, TypeId),
    FinishField(AutoTrait, TypeId),
    FinishOpaque(OpaqueId),
    LeaveStructural,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<(AutoTrait, TypeId)>() == 8);

impl AutoTrait {
    const BUILTIN: u32 = 1 << 31;

    fn of(graph: &crate::names::Graph, definition: DefId) -> Self {
        if let Some(marker) = graph.auto_marker(definition) {
            Self::builtin(marker)
        } else {
            let index = definition.ordinal();
            assert!(
                index < Self::BUILTIN,
                "auto trait definition arena exhausted"
            );
            Self(index)
        }
    }

    fn builtin(marker: AutoMarker) -> Self {
        Self(Self::BUILTIN | marker as u32)
    }

    fn marker(self) -> Option<AutoMarker> {
        (self.0 & Self::BUILTIN != 0).then(|| AutoMarker::ALL[(self.0 & !Self::BUILTIN) as usize])
    }

    fn definition(self, graph: &crate::names::Graph) -> Option<DefId> {
        match self.marker() {
            Some(marker) => graph.auto_marker_definition(marker),
            None => Some(DefId::new(self.0 as usize)),
        }
    }

    fn pointee(self, raw: bool, mutable: bool) -> Option<std::result::Result<Self, ()>> {
        use AutoMarker::{RefUnwindSafe, Send, Sync, Unpin, UnwindSafe};
        match (self.marker(), raw, mutable) {
            (Some(Unpin), ..) => None,
            (Some(Send | Sync), true, _) | (Some(UnwindSafe), false, true) => Some(Err(())),
            (Some(Send), false, false) => Some(Ok(Self::builtin(Sync))),
            (Some(UnwindSafe), _, _) => Some(Ok(Self::builtin(RefUnwindSafe))),
            _ => Some(Ok(self)),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum AutoTraitHead {
    Shape(Head),
    Tuple(usize),
    Function(usize),
}

impl AutoTraitHead {
    fn of(types: &Types, ty: TypeId) -> Self {
        match types.get(ty) {
            Shape::Tuple(fields) => Self::Tuple(types.lists.get(fields).len()),
            Shape::Function { parameters, .. } => Self::Function(types.lists.get(parameters).len()),
            // A range has an exact scalar base and domain. An explicit
            // impl for a generic non-null pointer pattern cannot suppress
            // structural proof for unrelated scalar ranges.
            Shape::Item(..) | Shape::Pattern(_, Some(_)) => Self::Shape(Head::Exact(ty)),
            _ => Self::Shape(Head::of(types, ty)),
        }
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn check_future_markers(&mut self) -> Result<()> {
        let goals = std::mem::take(&mut self.future_markers);
        if goals.is_empty() {
            return Ok(());
        }
        let mut assumptions = Assumptions::default();
        let mut proof = TraitProof::default();
        let mut terms = Terms::default();
        let mut region_proof = regions::Proof::default();
        let mut walk = regions::types::Walk::default();
        let mut loaded_owner: Option<Option<DefId>> = None;
        for (source, definition, subject, owner) in goals {
            if loaded_owner != Some(owner) {
                assumptions.clear();
                if let Some(owner) = owner {
                    assumptions.extend(self, owner, source)?;
                }
                loaded_owner = Some(owner);
            }
            let signature = owner.and_then(|owner| {
                self.typed.definitions[owner.index()]
                    .filter(|&ty| matches!(self.typed.types.get(ty), Shape::Function { .. }))
            });
            let mut binders = owner.map_or(0, |owner| {
                let base = signature.map_or_else(
                    || {
                        self.typed
                            .contracts
                            .arities
                            .get(&owner)
                            .copied()
                            .unwrap_or(0)
                    },
                    |ty| match self.typed.types.get(ty) {
                        Shape::Function { binders, .. } => binders,
                        _ => unreachable!(),
                    },
                );
                let body = self
                    .typed
                    .contracts
                    .body_universals
                    .get(&owner)
                    .copied()
                    .unwrap_or(base);
                self.family(owner).map_or(body, |family| family.regions)
            });
            let mut max_pending = 0u32;
            let mut observe = |ty: TypeId| {
                walk.any_free_region(&self.typed, ty, |region| {
                    match region {
                        Region::Pending(id) => max_pending = max_pending.max(id.get()),
                        Region::Bound { depth: 0, index } => binders = binders.max(index + 1),
                        _ => {}
                    }
                    false
                });
            };
            observe(subject);
            if let Some(storage) = self.typed.types.frame_storage(subject) {
                observe(storage);
            }
            if walk.exhausted {
                return Err(self.error(source, "region proof work budget exhausted"));
            }
            region_proof.start(binders, 0, &[]);
            if let Some(owner) = owner {
                if let Some(signature) = signature {
                    region_proof.signature(&self.typed, signature, owner, source);
                } else if self.typed.contracts.nominals.contains_key(&owner)
                    && let Some(nominal) = self.typed.definitions[owner.index()]
                {
                    region_proof.well_formed(&self.typed, nominal, true, source);
                }
                let input_owner = self.family(owner).map_or(owner, |family| family.parent);
                if let Some(&inputs) = self.typed.associated.header_inputs.get(&input_owner) {
                    region_proof.assume_input_formation(&self.typed, inputs, source);
                }
                for &(premise_site, premise) in &assumptions.implied {
                    region_proof.predicate(&self.typed, premise, true, premise_site);
                }
            }
            if max_pending != 0 {
                let Some(end) = max_pending
                    .checked_add(1)
                    .and_then(std::num::NonZeroU32::new)
                else {
                    return Err(self.error(source, "region proof work budget exhausted"));
                };
                region_proof.register_declaration_witnesses(end, source);
            }
            let application = Application {
                definition,
                subject,
                lifetimes: List::EMPTY,
                arguments: List::EMPTY,
            };
            let proven = proof.prove_application(
                self,
                source,
                &mut terms,
                &assumptions,
                application,
                &mut region_proof,
            )?;
            if !proven || !region_proof.outlives_satisfiable(self.graph, source)? {
                return Err(self.error(source, super::UNSATISFIED));
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn reserve_auto_trait_cache(&mut self) {
        self.typed
            .traits
            .auto_trait_cache
            .get_or_insert_with(Box::default);
    }

    pub(in crate::names::types) fn start_auto_trait_cache(&mut self) {
        if let Some(cache) = &mut self.typed.traits.auto_trait_cache {
            // The headers and fields are complete. These types predate all
            // speculative body allocations, which can be rewound.
            cache.stable_types = self.typed.types.shapes.len();
        }
    }

    pub(in crate::names::types) fn release_auto_trait_cache(&mut self) {
        self.typed.traits.auto_trait_cache = None;
    }

    pub(in crate::names::types::declarations) fn index_auto_trait_header(
        &mut self,
        definition: DefId,
        subject: TypeId,
    ) {
        let head = AutoTraitHead::of(&self.typed.types, subject);
        if let Some(proofs) = &mut self.typed.traits.auto_trait_cache {
            proofs.explicit.insert((definition, head));
        }
    }

    pub(in crate::names::types::declarations) fn auto_trait_has_explicit_header(
        &self,
        definition: DefId,
        subject: TypeId,
    ) -> bool {
        self.typed
            .traits
            .auto_trait_cache
            .as_ref()
            .is_some_and(|proofs| {
                let head = AutoTraitHead::of(&self.typed.types, subject);
                proofs.explicit.contains(&(definition, head))
                    || proofs
                        .explicit
                        .contains(&(definition, AutoTraitHead::Shape(Head::Parameter)))
            })
    }
}

impl TraitProof {
    pub(in crate::names::types) fn normalize_declaration_field_type(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        ty: TypeId,
        proof: &mut regions::Proof,
    ) -> Result<TypeId> {
        self.normalize_declaration_type(checker, source, assumptions, ty, proof)
    }

    // The enclosing proof still has to discharge every premise. A
    // cycle across an ordinary goal needs an independent sibling proof.
    pub(super) fn auto_cycle(
        &mut self,
        typed: &TypedCrate,
        key: Application,
        depth: u16,
    ) -> Outcome {
        if depth <= self.inductive_depth {
            self.blocked_cycles += 1;
        } else if Self::can_close_auto_cycle(typed, key) {
            return Outcome::Proven(Evidence::Builtin);
        }
        Outcome::Missing
    }

    fn can_close_auto_cycle(typed: &TypedCrate, key: Application) -> bool {
        if matches!(typed.types.get(key.subject), Shape::Opaque(..)) {
            return false;
        }
        if !key.has_regions(&typed.types) {
            return true;
        }
        // An open impl lifetime can be related by the caller, but that
        // relation does not furnish a base case for the recursive premise.
        let mut walk = regions::types::Walk::default();
        !key.uses_region(typed, &mut walk, |region| region != Region::Static) && !walk.exhausted
    }

    pub(super) fn prove_auto_trait(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        key: Option<Application>,
    ) -> Result<Outcome> {
        let Some(root) = key else {
            return Ok(Outcome::Deferred);
        };
        let root_trait = AutoTrait::of(checker.graph, root.definition);
        if checker
            .typed
            .traits
            .auto_trait_cache
            .as_ref()
            .is_some_and(|cache| cache.proven.contains(&(root_trait, root.subject)))
        {
            return Ok(Outcome::Proven(Evidence::Builtin));
        }
        let effects = (
            self.requirements.len(),
            self.equalities.len(),
            self.next_witness,
            self.witness_mode,
        );
        let mut state = self.scoped_selection_state();
        let previous_depth = std::mem::replace(&mut self.cycle_depth, u16::MAX);
        let revision = checker.type_publication_revision();
        let opaque_depth = self.opaque_depth;
        // Fields can fork the proof even when every explicit impl
        // (for a container, for instance) has just one premise.
        let aggregate = matches!(
            checker.typed.types.get(root.subject),
            Shape::Aggregate(..) | Shape::Tuple(..)
        );
        let saved = if aggregate && self.provisional_mark() == 0 {
            self.suspend_outer_subgoals()
        } else {
            None
        };
        let owns_scope = aggregate && self.begin_subgoals(checker, source, assumptions, false);
        let blocked = self.blocked_cycles;
        let mut result = self.auto_trait_fields(
            checker,
            source,
            terms,
            assumptions,
            (root_trait, root.subject),
        );
        // Lazy header publication invalidates the memo that a deferred
        // sibling needs. Replay a cyclic failure once in the updated scope.
        if owns_scope
            && matches!(result, Ok(Outcome::Missing))
            && self.blocked_cycles != blocked
            && revision != checker.type_publication_revision()
        {
            self.requirements.truncate(effects.0);
            self.equalities.truncate(effects.1);
            self.next_witness = effects.2;
            self.witness_mode = effects.3;
            self.opaque_depth = opaque_depth;
            self.cycle_depth = u16::MAX;
            result = self.auto_trait_fields(
                checker,
                source,
                terms,
                assumptions,
                (root_trait, root.subject),
            );
        }
        // A cycle back to this root or one of its children is
        // discharged when all fields succeed. A cycle through an
        // enclosing marker is still provisional until its proof ends.
        if self.cycle_depth >= self.depth {
            state.3 = self.cycle_hits;
        }
        self.cycle_depth = previous_depth.min(self.cycle_depth);
        self.opaque_depth = opaque_depth;
        if saved.is_some() {
            self.closed_subgoals = saved;
        } else if owns_scope {
            self.end_subgoals(checker)?;
        }
        if !matches!(result, Ok(Outcome::Proven(_))) {
            self.requirements.truncate(effects.0);
            self.equalities.truncate(effects.1);
            self.next_witness = effects.2;
            self.witness_mode = effects.3;
        } else if self
            .instance_scope
            .as_ref()
            .is_some_and(|(scope, _)| *scope == std::ptr::from_ref(assumptions).addr())
            && state == self.scoped_selection_state()
            && revision == checker.type_publication_revision()
            && effects.0 == self.requirements.len()
            && effects.1 == self.equalities.len()
            && !root.has_regions(&checker.typed.types)
            && root.has_concrete_inputs(&checker.typed.types)
            && !root.contains_projection(&checker.typed.types)
            && let Some(cache) = &mut checker.typed.traits.auto_trait_cache
            && root.subject.index() < cache.stable_types
            && cache.proven.len() < 65_536
        {
            // A concrete capture can reach explicit impls through its
            // fields. Only the root has a complete proof. Reuse it after
            // instance selection with no caller premises, outstanding
            // region requirements or provisional cycle assumptions.
            cache.proven.insert((root_trait, root.subject));
        }
        result
    }

    /// Proves a built-in auto trait that the crate never names. No impl
    /// can be written for it, so only the structural rules apply.
    pub(in crate::names::types::declarations::traits) fn prove_unnamed_auto_trait(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (marker, subject): (AutoMarker, TypeId),
    ) -> Result<bool> {
        let root = (AutoTrait::builtin(marker), subject);
        let outcome = self.auto_trait_fields(checker, source, terms, assumptions, root)?;
        Ok(matches!(outcome, Outcome::Proven(_)))
    }

    fn auto_trait_fields(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        root: (AutoTrait, TypeId),
    ) -> Result<Outcome> {
        let mut structural_path = Vec::new();
        let outcome = self.walk_auto_fields(
            checker,
            source,
            terms,
            assumptions,
            root,
            &mut structural_path,
        );
        // Early rejection or a failed query can leave the walk before its
        // exit markers. Remove only goals that this frame entered.
        for key in structural_path {
            self.active.remove(&key);
        }
        outcome
    }

    fn walk_auto_fields(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        root: (AutoTrait, TypeId),
        structural_path: &mut Vec<Application>,
    ) -> Result<Outcome> {
        let mut pending = vec![Obligation::Prove(root.0, root.1)];
        let mut seen = HashSet::default();
        let mut active_fields = checker.opaque_readiness.is_some().then(HashMap::default);
        let mut active_opaques = HashSet::default();
        let mut hidden_substitution: Option<Box<HiddenSubstitution>> = None;
        let mut structural = true;
        let mut waiting = Vec::new();
        let mut mark = 0;
        while let Some(task) = pending.pop() {
            let (trait_, subject) = match task {
                Obligation::Prove(trait_, subject) => (trait_, subject),
                Obligation::LeaveStructural => {
                    let key = structural_path
                        .pop()
                        .ok_or(Missing("structural marker goal"))?;
                    self.active.remove(&key);
                    continue;
                }
                Obligation::FinishOpaque(id) => {
                    active_opaques.remove(&id);
                    self.opaque_depth -= 1;
                    continue;
                }
                Obligation::FinishField(trait_, subject) => {
                    active_fields
                        .as_mut()
                        .ok_or(Missing("active field list"))?
                        .remove(&(trait_, subject));
                    continue;
                }
            };
            let item = (trait_, subject);
            let shape = checker.typed.types.get(subject);
            if let Shape::Opaque(id, ..) = shape
                && active_opaques.contains(&id)
            {
                return Err(checker.error(source, "cycle in opaque hidden-type proof dependencies"));
            }
            if !seen.insert(item) {
                if active_fields
                    .as_ref()
                    .and_then(|fields| fields.get(&item))
                    .is_some_and(|&depth| depth < self.opaque_depth)
                {
                    return Err(
                        checker.error(source, "cycle in opaque hidden-type proof dependencies")
                    );
                }
                continue;
            }
            checker.spend_trait_work(source)?;
            if checker
                .typed
                .traits
                .auto_trait_cache
                .as_ref()
                .is_some_and(|cache| cache.proven.contains(&item))
            {
                continue;
            }
            if let Some(fields) = &mut active_fields {
                fields.insert(item, self.opaque_depth);
                pending.push(Obligation::FinishField(trait_, subject));
            }
            if let Some(definition) = trait_.definition(checker.graph) {
                let key = Application {
                    definition,
                    subject,
                    lifetimes: List::EMPTY,
                    arguments: List::EMPTY,
                };
                let mut goal = Goal::from_application(&checker.typed.types, key);
                let opaque = matches!(shape, Shape::Parameter(..) | Shape::Projection(..));
                if item != root && (opaque || !assumptions.for_subject(subject).is_empty()) {
                    goal.assumption_only = true;
                    let assumed = if matches!(shape, Shape::Projection(..)) {
                        // Look up the written projection here. The field
                        // walk can normalize it once if that proof is absent.
                        self.select_uncached(checker, source, terms, assumptions, &goal, Some(key))
                    } else {
                        self.select(checker, source, terms, assumptions, &goal)
                    };
                    match assumed? {
                        Outcome::Proven(_) => {
                            structural = false;
                            continue;
                        }
                        Outcome::Missing => {}
                        outcome => return Ok(outcome),
                    }
                    goal.assumption_only = false;
                }
                if item != root && checker.metadata_work.is_some() {
                    checker.demand_impls_for_subject(source, definition, subject)?;
                }
                let mut explicit = checker.auto_trait_has_explicit_header(definition, subject);
                if !explicit && checker.header_readiness.is_some() {
                    checker.index_early_auto_trait_headers(source, key)?;
                    explicit = checker.auto_trait_has_explicit_header(definition, subject);
                }
                // The iterative traversal flattens nested records. Publish
                // their active marker goals just as recursive selection would,
                // so an impl reached through a field can close the right cycle.
                if item != root
                    && !explicit
                    && matches!(shape, Shape::Aggregate(..) | Shape::Tuple(..))
                {
                    match self.active.entry(key) {
                        std::collections::hash_map::Entry::Vacant(entry) => {
                            entry.insert((self.depth, self.opaque_depth));
                            structural_path.push(key);
                            pending.push(Obligation::LeaveStructural);
                        }
                        std::collections::hash_map::Entry::Occupied(_) => {
                            structural = false;
                            match self.select(checker, source, terms, assumptions, &goal)? {
                                Outcome::Proven(_) => continue,
                                outcome => return Ok(outcome),
                            }
                        }
                    }
                }
                if explicit {
                    structural = false;
                    // A written impl suppresses synthesis for the entire outer family.
                    if item == root {
                        return Ok(Outcome::Missing);
                    }
                    let blocked = self.blocked_cycles;
                    let prior = std::mem::replace(&mut self.cycle_depth, u16::MAX);
                    let outcome =
                        self.select_premise(checker, source, terms, assumptions, &goal)?;
                    let returns_here =
                        self.cycle_depth <= self.depth && self.cycle_depth > self.inductive_depth;
                    self.cycle_depth = prior.min(self.cycle_depth);
                    match outcome {
                        Outcome::Proven(_) => continue,
                        Outcome::Missing
                            if returns_here
                                && self.blocked_cycles != blocked
                                && self.opaque_depth == 0
                                && !pending.is_empty() =>
                        {
                            // A sibling may establish a marker blocked by an
                            // ordinary trait. Only wait at the cycle root,
                            // never at every fork along the returning path.
                            if waiting.is_empty() {
                                mark = self.provisional_mark();
                            }
                            waiting.push(goal);
                            continue;
                        }
                        outcome => return Ok(outcome),
                    }
                }
            }
            match shape {
                Shape::Future(id, regions, arguments)
                    if matches!(trait_.marker(), Some(AutoMarker::Send | AutoMarker::Sync)) =>
                {
                    if let Some(storage) = checker.typed.types.frame_storage(subject) {
                        pending.push(Obligation::Prove(trait_, storage));
                    } else if checker.typed.frames_prepared
                        || checker.graph.def(id.owner).site.is_none()
                    {
                        let Some(storage) = Self::resolve_future_marker_storage(
                            checker,
                            source,
                            terms,
                            (id, subject, regions, arguments),
                            &mut hidden_substitution,
                        )?
                        else {
                            return Ok(Outcome::Missing);
                        };
                        structural = false;
                        pending.push(Obligation::Prove(trait_, storage));
                    } else {
                        self.evidence.deferred_future_marker = true;
                        return Ok(Outcome::Missing);
                    }
                }
                Shape::Foreign(_)
                | Shape::Future(..)
                | Shape::Generator(..)
                | Shape::Coroutine(..) => {
                    return Ok(Outcome::Missing);
                }
                Shape::Object(_, bounds) => {
                    use crate::names::types::store::ObjectBound;
                    let present = trait_.definition(checker.graph).is_some_and(|definition| {
                        checker.typed.types.object_bound_list(bounds).iter().any(|bound| {
                            matches!(*bound, ObjectBound::Marker(def) | ObjectBound::InheritedMarker(def) if def == definition)
                        })
                    });
                    if !present {
                        return Ok(Outcome::Missing);
                    }
                }
                Shape::Reference(mutable, _, ty) | Shape::Pointer(mutable, ty) => {
                    match trait_.pointee(matches!(shape, Shape::Pointer(..)), mutable) {
                        Some(Ok(dependency)) => pending.push(Obligation::Prove(dependency, ty)),
                        Some(Err(())) => return Ok(Outcome::Missing),
                        None => {}
                    }
                }
                Shape::Array(ty, _)
                | Shape::DependentArray(ty, _)
                | Shape::Slice(ty)
                | Shape::Pattern(ty, _) => {
                    pending.push(Obligation::Prove(trait_, ty));
                }
                Shape::Tuple(fields) => pending.extend(
                    checker
                        .typed
                        .types
                        .lists
                        .get(fields)
                        .iter()
                        .rev()
                        .map(|&field| Obligation::Prove(trait_, field)),
                ),
                Shape::Aggregate(def, nominal, _, args) => {
                    // PhantomData has no stored fields, but owns its type
                    // argument for structural auto-trait selection.
                    if checker
                        .graph
                        .role(crate::names::source_bindings::Role::PhantomData)
                        == Some(def)
                        && let [Argument::Type(ty)] = checker.typed.types.arguments.get(args)
                        && let Some(ty) = ty.concrete()
                    {
                        pending.push(Obligation::Prove(trait_, ty));
                        continue;
                    }
                    checker.require_nominal_fields(nominal, source)?;
                    checker.prepare_const_application(subject)?;
                    let variants = checker.typed.aggregates.variants(nominal).len();
                    let start = pending.len();
                    for index in 0..variants {
                        let fields = checker.typed.aggregates.variants(nominal)[index]
                            .fields
                            .clone();
                        for field in fields {
                            let ty = checker.resolve_applied_field(source, subject, field)?;
                            pending.push(Obligation::Prove(
                                trait_,
                                ty.unwrap_or(checker.typed.aggregates.fields[field as usize].ty),
                            ));
                        }
                    }
                    // Visit sibling requirements in declaration order.
                    pending[start..].reverse();
                }
                Shape::Projection(..) => {
                    // Resolving a field projection can use a caller equation
                    // or introduce region obligations for the selected impl.
                    // Leave this proof in the requesting environment.
                    let result =
                        self.normalize_constraint_type(checker, source, assumptions, subject)?;
                    if result == subject {
                        return Ok(Outcome::Missing);
                    }
                    structural = false;
                    pending.push(Obligation::Prove(trait_, result));
                }
                Shape::Opaque(id, _, regions, arguments) => {
                    structural = false;
                    if !assumptions.has_opaque_contract(subject)
                        && let Some(definition) = trait_.definition(checker.graph)
                    {
                        let mut contract = Assumptions::default();
                        contract.extend_opaque_contract(checker, source, subject)?;
                        if contract.contains(Application {
                            definition,
                            subject,
                            lifetimes: List::EMPTY,
                            arguments: List::EMPTY,
                        }) {
                            continue;
                        }
                    }
                    if checker.graph.def(id.owner).site.is_some()
                        && !checker.require_opaque_body(source, id)?
                    {
                        return Ok(Outcome::Missing);
                    }
                    let declaration = checker
                        .typed
                        .opaque_returns
                        .as_ref()
                        .ok_or(Missing("opaque return table"))?
                        .get(id);
                    if declaration.trait_result {
                        return Ok(Outcome::Missing);
                    }
                    let Some(template) = declaration.hidden else {
                        return Ok(Outcome::Missing);
                    };
                    let types = &checker.typed.types;
                    let hidden = if types.has_regions(template) || types.has_parameters(template) {
                        let scratch = hidden_substitution.get_or_insert_with(Box::default);
                        checker.instantiate_hidden_type(
                            source,
                            id,
                            (regions, arguments),
                            template,
                            (terms, scratch),
                            false,
                        )?
                    } else {
                        template
                    };
                    self.opaque_depth = self.opaque_depth.checked_add(1).ok_or_else(|| {
                        checker.error(source, "opaque hidden-type proof work budget exhausted")
                    })?;
                    active_opaques.insert(id);
                    pending.push(Obligation::FinishOpaque(id));
                    pending.push(Obligation::Prove(trait_, hidden));
                }
                Shape::Parameter(..) => return Ok(Outcome::Missing),
                Shape::Closure(_, _, _, env) => pending.push(Obligation::Prove(trait_, env)),
                Shape::Never | Shape::Primitive(_) | Shape::Item(..) | Shape::Function { .. } => {}
            }
        }
        if !waiting.is_empty() {
            if !self.retain_sibling_premises(mark) {
                return Ok(Outcome::Missing);
            }
            for goal in waiting {
                match self.select(checker, source, terms, assumptions, &goal)? {
                    Outcome::Proven(_) => {}
                    outcome => return Ok(outcome),
                }
            }
        }
        // Structural cycles add no new requirements. The enclosing query
        // succeeds only after every reachable field has been visited.
        if structural
            && let Some(cache) = &mut checker.typed.traits.auto_trait_cache
            && cache.stable_types != 0
            && cache.proven.len() + seen.len() <= 65_536
        {
            // Publish only after the entire graph succeeds, including
            // dependencies that lie on a structural cycle.
            cache.proven.extend(
                seen.into_iter()
                    .filter(|&(_, ty)| ty.index() < cache.stable_types),
            );
        }
        Ok(Outcome::Proven(Evidence::Builtin))
    }

    fn resolve_future_marker_storage(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        (id, subject, regions, arguments): (OpaqueId, TypeId, List, List),
        hidden_substitution: &mut Option<Box<HiddenSubstitution>>,
    ) -> Result<Option<TypeId>> {
        let Some(template) = checker
            .typed
            .async_marker_storage(checker.graph, id.owner)?
        else {
            return Ok(None);
        };
        let types = &checker.typed.types;
        if checker.typed.async_function(id.owner).is_some()
            && (types.has_regions(template) || types.has_parameters(template))
        {
            let scratch = hidden_substitution.get_or_insert_with(Box::default);
            return checker
                .instantiate_hidden_type(
                    source,
                    id,
                    (regions, arguments),
                    template,
                    (terms, scratch),
                    false,
                )
                .map(Some);
        }
        if types.has_parameters(template) {
            return Self::instantiate_async_block_marker(
                checker,
                source,
                terms,
                (id, subject, arguments),
                template,
                hidden_substitution,
            );
        }
        Ok(Some(template))
    }

    fn instantiate_async_block_marker(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        (id, subject, arguments): (OpaqueId, TypeId, List),
        template: TypeId,
        hidden_substitution: &mut Option<Box<HiddenSubstitution>>,
    ) -> Result<Option<TypeId>> {
        if checker.graph.def(id.owner).site.is_none() {
            return Ok(None);
        }
        let Some(template_ty) =
            checker
                .typed
                .resumable_templates
                .as_deref()
                .and_then(|templates| {
                    templates.values().flatten().find_map(|&(_, ty)| {
                        match checker.typed.types.get(ty) {
                            Shape::Future(candidate, ..) if candidate == id => Some(ty),
                            _ => None,
                        }
                    })
                })
        else {
            return Ok(None);
        };
        if template_ty == subject {
            return Ok(Some(template));
        }
        let Shape::Future(_, _, template_args) = checker.typed.types.get(template_ty) else {
            return Ok(None);
        };
        let types = &checker.typed.types;
        let (Some(formals), Some(actuals)) = (
            types.arguments.get(template_args).get(1..),
            types.arguments.get(arguments).get(1..),
        ) else {
            return Ok(None);
        };
        if formals.is_empty() || formals.len() != actuals.len() {
            return Ok(None);
        }
        let pairs: Vec<_> = formals
            .iter()
            .zip(actuals)
            .filter_map(|(&formal, &actual)| {
                let def = match formal {
                    Argument::Type(term) => match types.get(term.concrete()?) {
                        Shape::Parameter(def, _) => def,
                        _ => return None,
                    },
                    Argument::Const(ConstArgument::Parameter(def)) => def,
                    Argument::Const(_) => return None,
                };
                Some((def, actual))
            })
            .collect();
        if pairs.is_empty() {
            return Ok(None);
        }
        let scratch = hidden_substitution.get_or_insert_with(Box::default);
        let substituted = Substitute::new(
            &mut checker.typed.types,
            terms,
            checker.graph,
            source,
            |parameter| {
                pairs
                    .iter()
                    .find_map(|&(def, actual)| (def == parameter).then_some(actual))
            },
        )
        .apply_reusing(template, &mut scratch.substitute)?;
        Ok(substituted.concrete())
    }
}
