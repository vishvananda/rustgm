use super::super::generics::substitute::{DeferredProjection, Scratch};
use super::selection::Head;
use super::{
    Application, Argument, Checker, ConstArgument, DefId, Goal, HashMap, HashSet, HeaderChecks,
    Implementation, List, Missing, Outcome, Predicate, Primitive, Region, Result, Shape, Site,
    Term, Terms, TypeId, Types, proof, regions, selection,
};
use crate::names::Kind;
use crate::names::external::CallTrait;
use crate::names::types::store::ObjectBound;
use crate::names::types::terms::{Failure, Relation};

fn has_definite_unsized_tail(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    mut ty: Term,
) -> Result<bool> {
    for _ in 0..128 {
        ty = terms.root(ty);
        let types = &checker.typed.types;
        ty = match terms.shape(types, ty) {
            Some(Shape::Slice(_) | Shape::Primitive(Primitive::Str) | Shape::Object(..)) => {
                return Ok(true);
            }
            // An object stays unsized while its generic arguments are open.
            None if terms.is_deferred_object(ty) => return Ok(true),
            Some(Shape::Tuple(fields)) => {
                let Some(last) = terms.list_len(types, ty, fields).checked_sub(1) else {
                    return Ok(false);
                };
                terms.list_child(types, ty, fields, last)
            }
            Some(Shape::Aggregate(def, nominal, _, args)) => {
                let aggregates = &checker.typed.aggregates;
                if let Some(applied) = ty.concrete()
                    && let Some(field) = aggregates.struct_tail(nominal)
                    && let Some(tail) = aggregates.applied_field(applied, field).resolved()
                {
                    ty = tail.into();
                    continue;
                }
                let Some(field) = checker.demand_struct_tail(nominal, source)? else {
                    return Ok(false);
                };
                let types = &checker.typed.types;
                if !types.has_parameters(field) {
                    field.into()
                } else if let Shape::Parameter(parameter, _) = types.get(field) {
                    let args = terms.item_arguments(types, ty, args);
                    let Some(Argument::Type(applied)) =
                        checker.generics.argument(def, args, parameter)
                    else {
                        return Ok(false);
                    };
                    applied
                } else if types.contains_projection(field) {
                    // Sizedness cannot refute a candidate while the applied
                    // tail still depends on associated type inference.
                    return Ok(false);
                } else {
                    let args = terms.item_arguments(types, ty, args).to_vec();
                    proof::substitute_type(checker, source, terms, field, Some(def), &[], &args)?
                }
            }
            _ => return Ok(false),
        };
    }
    Ok(false)
}

fn impossible_sized_parameter(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    owner: DefId,
    arguments: &[Argument],
) -> Result<bool> {
    for (index, argument) in checker.generics.range(owner).zip(arguments) {
        if checker.generics.parameters[index].sized
            && let Argument::Type(ty) = *argument
            && has_definite_unsized_tail(checker, source, terms, ty)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn instantiate_header(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    implementation: Implementation,
    projections: &mut Vec<DeferredProjection>,
) -> Result<(Goal, Vec<Argument>)> {
    instantiate_header_reusing(checker, source, terms, implementation, projections, None)
}

pub(super) fn instantiate_header_reusing(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    implementation: Implementation,
    projections: &mut Vec<DeferredProjection>,
    scratch: Option<&mut Scratch>,
) -> Result<(Goal, Vec<Argument>)> {
    let owner = implementation.owner;
    let arguments = proof::fresh_arguments(checker, terms, owner);
    // A projected argument can name an impl parameter. Relate the two
    // headers before trying to resolve it, even in a standalone crate.
    let projected = implementation
        .application
        .contains_projection(&checker.typed.types);
    let goal = proof::instantiate_with_scratch(
        checker,
        source,
        terms,
        implementation.application,
        (!arguments.is_empty()).then_some(owner),
        (&[], &arguments),
        (None, projected.then_some(projections), scratch),
    )?;
    Ok((goal, arguments))
}

pub(super) fn relate_inputs(
    types: &Types,
    terms: &mut Terms,
    left: &Goal,
    right: &Goal,
) -> std::result::Result<(), Failure> {
    let arguments = left
        .arguments
        .iter()
        .copied()
        .zip(right.arguments.iter().copied());
    for pair in arguments.clone() {
        if let (Argument::Const(left), Argument::Const(right)) = pair {
            terms.unify_consts(left, right)?;
        }
    }
    // An equality of impl inputs may be possible at some lifetime. Only the
    // type and const shapes can rule it out during this probe.
    terms.relate(types, left.subject, right.subject, Relation::Equal, true)?;
    for (left, right) in arguments {
        if let (Argument::Type(left), Argument::Type(right)) = (left, right) {
            terms.relate(types, left, right, Relation::Equal, true)?;
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct OverlapProof {
    memo: HashMap<Application, bool>,
    ordinary_traits: HashMap<DefId, bool>,
    object_parents: HashMap<DefId, HashSet<DefId>>,
    arguments: selection::ArgumentCandidates,
    candidates: Vec<u32>,
    negative: Option<Box<proof::TraitProof>>,
    comparison: Option<Box<proof::TraitProof>>,
    projections: Option<Box<proof::TraitProof>>,
    binders: regions::substitute::Substituter,
    work: usize,
    depth: usize,
}

impl HeaderChecks {
    pub(super) fn overlaps_derived_comparison(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        written: Implementation,
        derived: Application,
    ) -> Result<bool> {
        let types = &checker.typed.types;
        let Shape::Aggregate(owner, _, lifetimes, _) = types.get(derived.subject) else {
            unreachable!()
        };
        let synthesized = Implementation {
            owner,
            application: derived,
            methods: (0, 0),
            universals: u32::try_from(types.region_lists.get(lifetimes).len())?,
        };
        self.terms.reset();
        let mut projections = Vec::new();
        let (left, left_args) =
            instantiate_header(checker, source, &mut self.terms, written, &mut projections)?;
        let (right, right_args) = instantiate_header(
            checker,
            source,
            &mut self.terms,
            synthesized,
            &mut projections,
        )?;
        match relate_inputs(&checker.typed.types, &mut self.terms, &left, &right) {
            Ok(()) => {}
            Err(Failure::Budget) => return Err(checker.error(source, Failure::Budget.message())),
            Err(_) => return Ok(false),
        }
        if self.has_impossible_overlap_requirement(checker, source, written.owner, &left_args)?
            || self.has_impossible_overlap_requirement(checker, source, owner, &right_args)?
        {
            return Ok(false);
        }
        for argument in right_args {
            let Argument::Type(subject) = argument else {
                continue;
            };
            let mut premise = Goal {
                subject,
                ..Goal::from_application(&checker.typed.types, derived)
            };
            if let [rhs] = premise.arguments.as_mut_slice() {
                *rhs = Argument::Type(subject);
            }
            if !has_local_impl_input(checker, &mut self.terms, &premise) {
                continue;
            }
            let Some(premise) = premise
                .resolve(&mut checker.typed.types, &mut self.terms)
                .map_err(|failure| checker.error(source, failure.message()))?
            else {
                continue;
            };
            let types = &checker.typed.types;
            if !types.has_parameters(premise.subject)
                && !types.has_regions(premise.subject)
                && !premise.contains_projection(types)
            {
                let goal = Goal::from_application(types, premise);
                let proof = self.overlap_proof.get_or_insert_with(Box::default);
                let comparison = proof.comparison.get_or_insert_with(Box::default);
                if matches!(
                    comparison.select_callable_instance(checker, source, &mut self.terms, &goal)?,
                    Outcome::Missing
                ) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    pub(super) fn possible_overlap_projections(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        projections: Vec<DeferredProjection>,
    ) -> Result<bool> {
        if projections.is_empty() {
            return Ok(true);
        }
        self.overlap_proof
            .get_or_insert_with(Box::default)
            .projections
            .get_or_insert_with(Box::default)
            .project_overlap_inputs(checker, source, &mut self.terms, projections)
    }

    pub(super) fn has_negative_overlap_premise(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        headers: [(DefId, &[Argument]); 2],
    ) -> Result<bool> {
        if !headers.iter().any(|&(owner, _)| {
            checker
                .owner_predicates(owner)
                .iter()
                .any(|&(_, predicate)| matches!(predicate, Predicate::Trait(_)))
        }) {
            return Ok(false);
        }
        let terms = &mut self.terms;
        let checkpoint = terms.checkpoint();
        let overlap = self.overlap_proof.get_or_insert_with(Box::default);
        let result = overlap.negative_overlap_premise(checker, source, terms, headers);
        terms.resolve_checkpoint(checkpoint, false);
        result
    }

    pub(super) fn has_impossible_overlap_requirement(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        owner: DefId,
        arguments: &[Argument],
    ) -> Result<bool> {
        let terms = &mut self.terms;
        if impossible_sized_parameter(checker, source, terms, owner, arguments)? {
            return Ok(true);
        }
        if checker.owner_predicates(owner).is_empty() {
            return Ok(false);
        }
        self.overlap_proof
            .get_or_insert_with(Box::default)
            .impossible_predicates(checker, source, terms, owner, arguments)
    }
}

impl OverlapProof {
    fn negative_overlap_premise(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        headers: [(DefId, &[Argument]); 2],
    ) -> Result<bool> {
        // Name the still-open inputs with rigid parameters from the related
        // headers. A negative proof must hold for those inputs without
        // picking a more specific instantiation.
        for sized in [true, false] {
            for (owner, arguments) in headers {
                for (index, &argument) in checker.generics.range(owner).zip(arguments) {
                    let formal = &checker.generics.parameters[index];
                    if formal.sized != sized {
                        continue;
                    }
                    let types = &checker.typed.types;
                    let result = match argument {
                        Argument::Type(term)
                            if terms.shape(types, terms.find_root(term)).is_none() =>
                        {
                            let declared = checker.typed.definition_type(formal.def)?;
                            terms.relate(types, term, declared.into(), Relation::Equal, true)
                        }
                        Argument::Const(value)
                            if matches!(terms.const_root(value), ConstArgument::Infer(_)) =>
                        {
                            terms.unify_consts(value, ConstArgument::Parameter(formal.def))
                        }
                        _ => continue,
                    };
                    result.map_err(|failure| checker.error(source, failure.message()))?;
                }
            }
        }
        let mut premises = Vec::new();
        for (owner, arguments) in headers {
            for index in 0..checker.owner_predicates(owner).len() {
                let (site, Predicate::Trait(application)) = checker.owner_predicates(owner)[index]
                else {
                    continue;
                };
                if application.contains_projection(&checker.typed.types) {
                    continue;
                }
                let goal = proof::instantiate(
                    checker,
                    source,
                    terms,
                    application,
                    Some(owner),
                    (&[], arguments),
                    None,
                )?;
                if let Some(application) = goal
                    .resolve(&mut checker.typed.types, terms)
                    .map_err(|failure| checker.error(source, failure.message()))?
                {
                    premises.push((site, application));
                }
            }
        }
        let mut assumptions = proof::Assumptions::default();
        let mut predicates = Vec::new();
        for &(_, application) in &premises {
            let types = &checker.typed.types;
            let goal = Goal::from_application(types, application);
            let shape = terms
                .shape(types, goal.subject)
                .ok_or(Missing("type shape"))?;
            checker.demand_impls_for_shape(source, goal.definition, Some(shape))?;
            let head = Head::of_shape(&checker.typed.types, goal.subject, shape);
            if Self::negative_candidates(checker, goal.definition, head)
                .next()
                .is_none()
            {
                continue;
            }
            assumptions.clear();
            predicates.clear();
            predicates.extend(premises.iter().filter_map(|&(site, other)| {
                (other != application).then_some((site, Predicate::Trait(other)))
            }));
            assumptions.extend_predicates(checker, source, &predicates)?;
            if self.prove_negative(checker, source, terms, &goal, &assumptions)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn impossible_predicates(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        owner: DefId,
        arguments: &[Argument],
    ) -> Result<bool> {
        for index in 0..checker.owner_predicates(owner).len() {
            let impossible = match checker.owner_predicates(owner)[index].1 {
                Predicate::Capability(ty, regions::Capability::Sized, _) => {
                    let ty = proof::substitute_type(
                        checker,
                        source,
                        terms,
                        ty,
                        Some(owner),
                        &[],
                        arguments,
                    )?;
                    has_definite_unsized_tail(checker, source, terms, ty)?
                }
                Predicate::Trait(application)
                    if !application.contains_projection(&checker.typed.types) =>
                {
                    let goal = proof::instantiate(
                        checker,
                        source,
                        terms,
                        application,
                        Some(owner),
                        (&[], arguments),
                        None,
                    )?;
                    self.impossible_trait(checker, source, terms, &goal, List::EMPTY)?
                }
                Predicate::Trait(application) => Self::impossible_projected_call(
                    checker,
                    source,
                    terms,
                    owner,
                    arguments,
                    application,
                )?,
                Predicate::ProjectionEq(left, right)
                    if !checker.typed.types.has_parameters(right)
                        && !checker.typed.types.has_regions(right)
                        && !checker.typed.types.contains_projection(right) =>
                {
                    // A closed projection in a condition can refute the
                    // shared input, as in `T: Erase<Repr = Handle>` when
                    // `<u8 as Erase>::Repr` normalizes to `u8`.
                    let mut requests = Vec::new();
                    proof::substitute_condition_type(
                        checker,
                        source,
                        terms,
                        left,
                        (Some(owner), &[], arguments),
                        Some(&mut requests),
                    )?;
                    if let [request] = requests.as_mut_slice()
                        && request.original == left
                    {
                        request.result = right.into();
                        let open = request.family.is_none().then(|| {
                            (
                                request.member,
                                request.subject,
                                request.regions,
                                request.arguments.clone(),
                            )
                        });
                        if !self
                            .projections
                            .get_or_insert_with(Box::default)
                            .project_overlap_inputs(checker, source, terms, requests)?
                        {
                            true
                        } else if let Some((member, subject, regions, args)) = open {
                            self.impossible_projection_eq(
                                checker,
                                source,
                                terms,
                                (member, subject, regions, args),
                                right,
                            )?
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                }
                Predicate::ForAll(id) => {
                    self.impossible_quantified_trait(checker, source, terms, owner, arguments, id)?
                }
                _ => false,
            };
            if impossible {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn impossible_projected_call(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        owner: DefId,
        arguments: &[Argument],
        application: Application,
    ) -> Result<bool> {
        // Projected callback arguments need not be known to exclude a
        // non-callable receiver. A local nominal still needs a possible
        // call impl, even for F: FnMut(&G::Weight) with G left open.
        let definition = application.definition;
        let types = &checker.typed.types;
        if let Shape::Parameter(parameter, _) = types.get(application.subject)
            && let Some(Argument::Type(subject)) =
                checker.generics.argument(owner, arguments, parameter)
        {
            if let Some(kind) = checker.graph.call_trait(definition) {
                return Ok(lacks_builtin_call(checker, terms, subject, kind, &[]));
            }
            if checker.graph.source_call_trait(definition)
                && let Some(Shape::Aggregate(nominal, ..)) =
                    terms.shape(types, terms.find_root(subject))
                && checker.graph.def(nominal).site.is_some()
            {
                return Ok(!checker.has_nominal_candidate(source, definition, nominal)?);
            }
        }
        Ok(false)
    }

    /// A quantified trait premise, such as the `for<'a, 'b>` premise of
    /// `F: FnMut(&T, &T) -> bool`, holds only if every instance of its
    /// binder holds. Lifetimes never separate impl headers, so an instance
    /// with no possible implementation refutes the whole premise.
    fn impossible_quantified_trait(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        owner: DefId,
        arguments: &[Argument],
        id: regions::quantified::Id,
    ) -> Result<bool> {
        let clause = checker.typed.quantified(id);
        let Predicate::Trait(application) = clause.predicate else {
            return Ok(false);
        };
        if application.contains_projection(&checker.typed.types) {
            return Self::impossible_projected_call(
                checker,
                source,
                terms,
                owner,
                arguments,
                application,
            );
        }
        let lifetimes = vec![Region::Static; clause.regions as usize];
        let Predicate::Trait(instance) =
            clause.open(&mut checker.typed.types, &mut self.binders, &lifetimes)
        else {
            return Ok(false);
        };
        let goal = proof::instantiate(
            checker,
            source,
            terms,
            instance,
            Some(owner),
            (&[], arguments),
            None,
        )?;
        self.impossible_trait(checker, source, terms, &goal, application.lifetimes)
    }

    /// An object can witness its principal and supertraits without an impl
    /// row. Other ordinary traits still need a possible implementation.
    fn object_may_witness(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        subject: Term,
        goal: &Goal,
        quantified: List,
    ) -> Result<bool> {
        let required = goal.definition;
        let types = &checker.typed.types;
        // The demanded header path records all upcasts on the object itself,
        // even while one of its type arguments is an inference variable.
        let mut principal = None;
        let mut parents = false;
        let mut candidates = Vec::new();
        if let Some(bounds) = terms.object_bound_terms(types, subject) {
            for (bound, arguments) in bounds {
                let (def, inputs) = match bound {
                    ObjectBound::Principal(def, inputs) => {
                        principal = Some(def);
                        (def, inputs)
                    }
                    ObjectBound::Supertrait(def, inputs) => {
                        parents = true;
                        (def, inputs)
                    }
                    _ => continue,
                };
                if def != required {
                    continue;
                }
                // An object with a single early lifetime cannot supply a
                // promise for all lifetimes, even at the static instance.
                if types.region_lists.get(quantified).iter()
                    .zip(types.region_lists.get(inputs.lifetimes))
                    .any(|(needed, given)| matches!(needed, Region::Bound { depth: 0, .. })
                        && !matches!(given, Region::Bound { depth: 0, index } if *index < inputs.binders))
                {
                    continue;
                }
                if arguments.is_empty() {
                    return Ok(true);
                }
                candidates.push(arguments.to_vec());
            }
        }
        for arguments in candidates {
            let offered = Goal {
                definition: required,
                subject,
                arguments,
                lifetimes: List::EMPTY,
                origin: None,
                assumption_only: false,
            };
            let checkpoint = terms.checkpoint();
            let result = relate_inputs(types, terms, &offered, goal);
            terms.resolve_checkpoint(checkpoint, false);
            if !matches!(result, Err(Failure::Mismatch | Failure::Occurs)) {
                return Ok(true);
            }
        }
        let Some(principal) = principal.filter(|&def| !parents && def != required) else {
            return Ok(false);
        };
        // Linear headers can form the target before the principal's bounds
        // are available. Read the completed declarations once per principal.
        if let Some(known) = self.object_parents.get(&principal) {
            return Ok(known.contains(&required));
        }
        let mut seen = HashSet::default();
        let mut pending = vec![principal];
        while let Some(def) = pending.pop() {
            if !seen.insert(def) {
                continue;
            }
            self.work += 1;
            if self.work >= 1_000_000 {
                return Ok(true);
            }
            pending.extend(
                checker
                    .direct_upcast_supertraits(def)?
                    .into_iter()
                    .map(|(_, goal)| goal.definition),
            );
        }
        let possible = seen.contains(&required);
        self.object_parents.insert(principal, seen);
        Ok(possible)
    }

    fn impossible_trait(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        quantified: List,
    ) -> Result<bool> {
        let root = terms.root(goal.subject);
        let types = &checker.typed.types;
        if let Some(marker) = checker.source_shape_marker(goal.definition) {
            let imported_sealed = checker.graph.def(goal.definition).site.is_none()
                && checker
                    .graph
                    .policy_flag(goal.definition, crate::names::api_policy::DENY_IMPL);
            return Ok(
                marker.implemented_by(terms.shape(types, root)) == Some(false)
                    && (imported_sealed
                        || checker.graph.requests_feature("with_negative_coherence")),
            );
        }
        if matches!(
            terms.shape(types, root),
            Some(Shape::Function { .. } | Shape::Item(..) | Shape::Closure(..))
        ) && checker.graph.source_call_trait(goal.definition)
        {
            return Ok(false);
        }
        if let Some(kind) = checker.graph.call_trait(goal.definition) {
            return Ok(lacks_builtin_call(
                checker,
                terms,
                root,
                kind,
                &goal.arguments,
            ));
        }
        let imported = checker.graph.def(goal.definition).site.is_none();
        // Compiler-provided traits can have evidence outside the impl index.
        let ordinary = *self
            .ordinary_traits
            .entry(goal.definition)
            .or_insert_with(|| {
                let definition = checker.graph.def(goal.definition);
                definition.kind == Kind::Trait
                    && (!imported
                        || checker
                            .graph
                            .metadata
                            .as_ref()
                            .is_some_and(|metadata| metadata.locate(goal.definition).is_some()))
                    && !checker.is_auto_trait(goal.definition)
                    && !checker
                        .graph
                        .source_trait_has_builtin_impls(goal.definition)
            });
        if !ordinary || self.depth >= 64 || self.work >= 1_000_000 {
            return Ok(false);
        }
        if matches!(terms.shape(types, root), Some(Shape::Object(..)) | None)
            && self.object_may_witness(checker, terms, root, goal, quantified)?
        {
            return Ok(false);
        }
        let key = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?;
        if std::iter::once(goal.subject)
            .chain(
                goal.arguments
                    .iter()
                    .filter_map(|argument| match *argument {
                        Argument::Type(ty) => Some(ty),
                        Argument::Const(_) => None,
                    }),
            )
            .any(|input| could_be_downstream_local(checker, terms, input, 0))
        {
            return Ok(false);
        }
        let key = key.filter(|&key| {
            let types = &checker.typed.types;
            !key.contains_projection(types)
                && !types.has_parameters(key.subject)
                && types
                    .arguments
                    .get(key.arguments)
                    .iter()
                    .all(|&arg| match arg {
                        Argument::Type(ty) => !ty.may_have_parameters(types),
                        Argument::Const(value) => value.is_closed(),
                    })
        });
        if imported {
            // An owned input closes the orphan question even when its
            // element type or array length is still an inference variable.
            // Load all headers for the known subject head before refuting it.
            let root = terms.root(root);
            let shape = terms.shape(&checker.typed.types, root);
            // No crate can add an implementation of a `#[fundamental]`
            // trait upstream without a breaking change, so the known
            // headers also refute foreign inputs (`&str: !FnMut`).
            let fundamental = checker
                .graph
                .policy_flag(goal.definition, crate::names::api_policy::FUNDAMENTAL);
            if !fundamental && !has_local_impl_input(checker, terms, goal) {
                if checker.graph.requests_feature("with_negative_coherence")
                    && let Some(shape) = shape
                {
                    return self.explicit_negative(checker, source, terms, goal, shape);
                }
                return Ok(false);
            }
            checker.demand_impls_for_shape(source, goal.definition, shape)?;
        }
        // Keep room for the premises shared across overlapping pairs. A
        // chain of one-off nested obligations mainly needs cycle detection.
        let retain = self.memo.len() < if self.depth == 0 { 4096 } else { 512 };
        if let Some(key) = key {
            if let Some(&impossible) = self.memo.get(&key) {
                return Ok(impossible);
            }
            // A recursive goal remains possible until every candidate below
            // it has been ruled out. It cannot refute its own ancestor.
            self.memo.insert(key, false);
        }
        self.depth += 1;
        let root = terms.root(root);
        let result = self.impossible_candidates(checker, source, terms, goal, root, key);
        self.depth -= 1;
        if let Some(key) = key {
            if retain && matches!(result, Ok(true)) {
                self.memo.insert(key, true);
            } else {
                self.memo.remove(&key);
            }
        }
        result
    }

    fn explicit_negative(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        shape: Shape<Term>,
    ) -> Result<bool> {
        checker.demand_impls_for_shape(source, goal.definition, Some(shape))?;
        let root = terms.root(goal.subject);
        let head = Head::of_shape(&checker.typed.types, root, shape);
        let mut negative = Self::negative_candidates(checker, goal.definition, head).peekable();
        if negative.peek().is_none() {
            return Ok(false);
        }
        if head == Head::Slice
            && negative
                .any(|implementation| universal_slice_negative(checker, goal, implementation))
        {
            return Ok(true);
        }
        drop(negative);
        self.prove_negative(checker, source, terms, goal, &proof::Assumptions::default())
    }

    fn negative_candidates<'a>(
        checker: &'a Checker<'_>,
        definition: DefId,
        head: Head,
    ) -> impl Iterator<Item = Implementation> + 'a {
        [head, Head::Parameter]
            .into_iter()
            .flat_map(move |head| {
                checker
                    .typed
                    .traits
                    .candidates_for((definition, head), false)
            })
            .map(|&index| checker.typed.traits.implementations[index as usize])
            .filter(|implementation| {
                checker
                    .graph
                    .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
            })
    }

    fn prove_negative(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        assumptions: &proof::Assumptions,
    ) -> Result<bool> {
        let checkpoint = terms.checkpoint();
        let proof = self.negative.get_or_insert_with(Box::default);
        let outcome = proof.prove(checker, source, terms, assumptions, goal, None);
        let subject = terms.find_root(goal.subject);
        let shape = terms.shape(&checker.typed.types, subject);
        let implied = proof
            .requirements
            .iter()
            .all(|&requirement| match requirement {
                Predicate::WellFormed(ty) => Some(ty) == subject.concrete(),
                // A well-formed reference carries the outlives premise for its
                // referent, including when its region was bound by an impl.
                Predicate::Type(ty, region) => {
                    matches!(shape, Some(Shape::Reference(_, bound, referent))
                if bound == region && referent.concrete() == Some(ty))
                }
                Predicate::Region(left, right) => left == right || left == Region::Static,
                _ => false,
            });
        let refuted = proof.evidence.rejected_negative
            && implied
            && proof.equalities.is_empty()
            && terms.preserves_bindings(&checkpoint);
        terms.resolve_checkpoint(checkpoint, false);
        outcome.map(|_| refuted)
    }

    fn impossible_candidates(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        root: Term,
        key: Option<Application>,
    ) -> Result<bool> {
        let types = &mut checker.typed.types;
        let head = match terms.shape(types, root) {
            Some(shape) => Head::of_shape(types, root, shape),
            None if terms.is_deferred_object(root) => {
                Head::Object(object_principal(types, terms, root))
            }
            None => return Err(Missing("type shape").into()),
        };
        let exact = key.and_then(|key| {
            selection::exact_arguments(types, key.arguments).then_some(key.arguments)
        });
        let arguments = selection::ArgumentKey::new(
            exact,
            selection::nominal_term_arguments(types, terms, root),
        );
        let start = self.candidates.len();
        for head in [head, Head::Parameter] {
            let bucket = (goal.definition, Some(head));
            self.arguments
                .prepare(&checker.typed, bucket, false, arguments);
            if let Some(groups) = self.arguments.matching(bucket, false, arguments) {
                self.candidates
                    .extend(groups.into_iter().flatten().copied());
            } else {
                self.candidates.extend_from_slice(
                    checker
                        .typed
                        .traits
                        .candidates_for((goal.definition, head), false),
                );
            }
            if let Some(indices) = checker
                .typed
                .traits
                .reservations
                .as_ref()
                .and_then(|buckets| buckets.get(&(goal.definition, head)))
            {
                self.candidates.extend_from_slice(indices.as_slice());
            }
        }
        let result = self.refute_candidates(checker, source, terms, goal, start);
        self.candidates.truncate(start);
        result
    }

    fn refute_candidates(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        start: usize,
    ) -> Result<bool> {
        for slot in start..self.candidates.len() {
            if self.work >= 1_000_000 {
                return Ok(false);
            }
            self.work += 1;
            let implementation =
                checker.typed.traits.implementations[self.candidates[slot] as usize];
            if checker
                .graph
                .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
            {
                // A negative header participates in overlap checks, but
                // cannot witness a positive premise of another impl.
                continue;
            }
            let checkpoint = terms.checkpoint();
            let result = self.impossible_candidate(checker, source, terms, goal, implementation);
            terms.resolve_checkpoint(checkpoint, false);
            if !result? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn impossible_candidate(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        implementation: Implementation,
    ) -> Result<bool> {
        let mut projections = Vec::new();
        let (header, arguments) =
            instantiate_header(checker, source, terms, implementation, &mut projections)?;
        match relate_inputs(&checker.typed.types, terms, &header, goal) {
            Err(Failure::Mismatch | Failure::Occurs) => return Ok(true),
            Err(Failure::Budget) => return Err(checker.error(source, Failure::Budget.message())),
            Err(_) => return Ok(false),
            Ok(()) => {}
        }
        if !projections.is_empty()
            && !self
                .projections
                .get_or_insert_with(Box::default)
                .project_overlap_inputs(checker, source, terms, projections)?
        {
            return Ok(true);
        }
        let owner = implementation.owner;
        if impossible_sized_parameter(checker, source, terms, owner, &arguments)? {
            return Ok(true);
        }
        self.impossible_predicates(checker, source, terms, owner, &arguments)
    }

    fn impossible_projection_eq(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        (member, subject, lifetimes, arguments): (DefId, Term, List, Vec<Argument>),
        expected: TypeId,
    ) -> Result<bool> {
        let definition = checker.typed.types.declaring_trait(member);
        if checker.family(member).is_some() || self.depth >= 64 || self.work >= 1_000_000 {
            return Ok(false);
        }
        let imported = checker.graph.def(definition).site.is_none();
        let ordinary = *self.ordinary_traits.entry(definition).or_insert_with(|| {
            let def = checker.graph.def(definition);
            def.kind == Kind::Trait
                && (!imported
                    || checker
                        .graph
                        .metadata
                        .as_ref()
                        .is_some_and(|metadata| metadata.locate(definition).is_some()))
                && !checker.is_auto_trait(definition)
                && !checker.graph.source_trait_has_builtin_impls(definition)
        });
        if !ordinary {
            return Ok(false);
        }
        let goal = Goal {
            definition,
            assumption_only: false,
            origin: None,
            subject,
            lifetimes,
            arguments,
        };
        let root = terms.root(goal.subject);
        let Some(shape) = terms.shape(&checker.typed.types, root) else {
            return Ok(false);
        };
        if matches!(shape, Shape::Object(..)) {
            return Ok(false);
        }
        if std::iter::once(goal.subject)
            .chain(
                goal.arguments
                    .iter()
                    .filter_map(|argument| match *argument {
                        Argument::Type(ty) => Some(ty),
                        Argument::Const(_) => None,
                    }),
            )
            .any(|input| could_be_downstream_local(checker, terms, input, 0))
        {
            return Ok(false);
        }
        if imported {
            let fundamental = checker
                .graph
                .policy_flag(definition, crate::names::api_policy::FUNDAMENTAL);
            if !fundamental && !has_local_impl_input(checker, terms, &goal) {
                return Ok(false);
            }
            checker.demand_impls_for_shape(source, definition, Some(shape))?;
        }
        let types = &mut checker.typed.types;
        let head = Head::of_shape(types, root, shape);
        if checker
            .typed
            .traits
            .reservations
            .as_ref()
            .is_some_and(|buckets| {
                [head, Head::Parameter].into_iter().any(|head| {
                    buckets
                        .get(&(definition, head))
                        .is_some_and(|list| !list.as_slice().is_empty())
                })
            })
        {
            return Ok(false);
        }
        let arguments = selection::ArgumentKey::new(
            None,
            selection::nominal_term_arguments(types, terms, root),
        );
        let start = self.candidates.len();
        for head in [head, Head::Parameter] {
            let bucket = (definition, Some(head));
            self.arguments
                .prepare(&checker.typed, bucket, false, arguments);
            if let Some(groups) = self.arguments.matching(bucket, false, arguments) {
                self.candidates
                    .extend(groups.into_iter().flatten().copied());
            } else {
                self.candidates.extend_from_slice(
                    checker
                        .typed
                        .traits
                        .candidates_for((definition, head), false),
                );
            }
        }
        self.depth += 1;
        let result = self.refute_projection_candidates(
            checker,
            source,
            terms,
            (&goal, member, expected),
            start,
        );
        self.depth -= 1;
        self.candidates.truncate(start);
        result
    }

    fn refute_projection_candidates(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        (goal, member, expected): (&Goal, DefId, TypeId),
        start: usize,
    ) -> Result<bool> {
        for slot in start..self.candidates.len() {
            if self.work >= 1_000_000 {
                return Ok(false);
            }
            self.work += 1;
            let implementation =
                checker.typed.traits.implementations[self.candidates[slot] as usize];
            if checker
                .graph
                .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
            {
                continue;
            }
            let checkpoint = terms.checkpoint();
            let result = self.refute_projection_candidate(
                checker,
                source,
                terms,
                (goal, member, expected),
                implementation,
            );
            terms.resolve_checkpoint(checkpoint, false);
            if !result? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn refute_projection_candidate(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        (goal, member, expected): (&Goal, DefId, TypeId),
        implementation: Implementation,
    ) -> Result<bool> {
        let mut projections = Vec::new();
        let (header, arguments) =
            instantiate_header(checker, source, terms, implementation, &mut projections)?;
        match relate_inputs(&checker.typed.types, terms, &header, goal) {
            Err(Failure::Mismatch | Failure::Occurs) => return Ok(true),
            Err(Failure::Budget) => return Err(checker.error(source, Failure::Budget.message())),
            Err(_) => return Ok(false),
            Ok(()) => {}
        }
        if !projections.is_empty()
            && !self
                .projections
                .get_or_insert_with(Box::default)
                .project_overlap_inputs(checker, source, terms, projections)?
        {
            return Ok(true);
        }
        let Some(definition) = checker
            .typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.find_definition(implementation.owner, member))
        else {
            return Ok(false);
        };
        if checker
            .graph
            .policy_flag(definition, crate::names::api_policy::DEFAULT)
        {
            return Ok(false);
        }
        let template = checker.complete_selected_type(source, definition)?;
        if checker.typed.types.contains_projection(template) {
            return Ok(false);
        }
        let actual = proof::substitute_type(
            checker,
            source,
            terms,
            template,
            Some(implementation.owner),
            &[],
            &arguments,
        )?;
        match terms.relate(
            &checker.typed.types,
            actual,
            expected.into(),
            Relation::TraitEqual,
            true,
        ) {
            Err(Failure::Mismatch | Failure::Occurs) => Ok(true),
            Err(Failure::Budget) => Err(checker.error(source, Failure::Budget.message())),
            Ok(()) | Err(_) => Ok(false),
        }
    }
}

fn universal_slice_negative(
    checker: &Checker<'_>,
    goal: &Goal,
    implementation: Implementation,
) -> bool {
    let header = implementation.application;
    if !goal.arguments.is_empty()
        || goal.lifetimes != List::EMPTY
        || header.arguments != List::EMPTY
        || header.lifetimes != List::EMPTY
        || implementation.universals != 0
    {
        return false;
    }
    let types = &checker.typed.types;
    let Shape::Slice(element) = types.get(header.subject) else {
        return false;
    };
    let Shape::Parameter(parameter, _) = types.get(element) else {
        return false;
    };
    let [formal] = &checker.generics.parameters[checker.generics.range(implementation.owner)]
    else {
        return false;
    };
    // Slice formation already requires a Sized element. An otherwise
    // unconstrained negative header covers every possible element here.
    formal.def == parameter && formal.required == 0
        && checker.owner_predicates(implementation.owner).iter().all(|&(_, predicate)| {
            matches!(predicate, Predicate::Capability(ty, regions::Capability::Sized, _) if ty == element)
        })
}

/// Whether no type of `subject`'s shape can implement the builtin call trait
/// `kind`. The builtin `Fn`, `FnMut` and `FnOnce` stand for core's
/// `#[fundamental]` traits, which no crate implements explicitly: only
/// callable values, callable objects and references that forward to them
/// can satisfy one. A still-open subject remains possible.
fn lacks_builtin_call(
    checker: &Checker<'_>,
    terms: &mut Terms,
    mut subject: Term,
    mut kind: CallTrait,
    arguments: &[Argument],
) -> bool {
    let types = &checker.typed.types;
    loop {
        subject = terms.root(subject);
        match terms.shape(&checker.typed.types, subject) {
            Some(Shape::Reference(mutable, _, referent)) => {
                // `&F` forwards each call trait to `F: Fn`; `&mut F` forwards
                // `FnMut` and `FnOnce` to `F: FnMut` and never implements `Fn`.
                let Some(forwarded) = kind.forwarded(mutable) else {
                    return true;
                };
                kind = forwarded;
                subject = referent;
            }
            Some(Shape::Function { .. }) => {
                return incompatible_signature(types, terms, subject, arguments);
            }
            Some(Shape::Object(..)) | None
                if terms.object_bound_terms(types, subject).is_some() =>
            {
                let offered = terms
                    .object_bound_terms(types, subject)
                    .into_iter()
                    .flatten()
                    .find_map(|(bound, args)| {
                        let (ObjectBound::Principal(def, _) | ObjectBound::Supertrait(def, _)) =
                            bound
                        else {
                            return None;
                        };
                        checker
                            .graph
                            .call_trait(def)
                            .filter(|&given| given <= kind)?;
                        args.first().copied()
                    });
                return match offered {
                    Some(Argument::Type(signature)) => {
                        incompatible_signature(types, terms, signature, arguments)
                    }
                    _ => true,
                };
            }
            None
            | Some(
                Shape::Parameter(..)
                | Shape::Projection(..)
                | Shape::Opaque(..)
                | Shape::Item(..)
                | Shape::Closure(..),
            ) => return false,
            Some(_) => return true,
        }
    }
}

fn incompatible_signature(
    types: &Types,
    terms: &mut Terms,
    signature: Term,
    arguments: &[Argument],
) -> bool {
    let signature = terms.root(signature);
    let Some(Shape::Function {
        unsafe_,
        abi,
        variadic,
        binders,
        ..
    }) = terms.shape(types, signature)
    else {
        return false;
    };
    if unsafe_ || variadic || abi != crate::names::types::store::Abi::Rust {
        return true;
    }
    let [Argument::Type(required)] = arguments else {
        return false;
    };
    let required = terms.root(*required);
    if !matches!(terms.shape(types, required), Some(Shape::Function { binders: needed, .. }) if binders == needed)
    {
        return false;
    }
    let checkpoint = terms.checkpoint();
    let result = terms.relate(types, signature, required, Relation::Equal, true);
    terms.resolve_checkpoint(checkpoint, false);
    matches!(result, Err(Failure::Mismatch | Failure::Occurs))
}

fn object_principal(types: &Types, terms: &Terms, root: Term) -> Option<DefId> {
    let (ObjectBound::Principal(def, _), _) = terms.object_bound_terms(types, root)?.next()? else {
        return None;
    };
    Some(def)
}

fn has_local_impl_input(checker: &Checker<'_>, terms: &mut Terms, goal: &Goal) -> bool {
    let arguments = goal
        .arguments
        .iter()
        .filter_map(|argument| match *argument {
            Argument::Type(ty) => Some(ty),
            Argument::Const(_) => None,
        });
    std::iter::once(goal.subject)
        .chain(arguments)
        .any(|input| is_local_input(checker, terms, input, 0))
}

/// Whether `input` is local to this crate for the orphan rules: a local
/// nominal or object type, possibly behind references and `#[fundamental]`
/// constructors such as `Box` and `Pin`. A fundamental constructor of a
/// local type is local, so no other crate can implement a trait for it.
fn is_local_input(checker: &Checker<'_>, terms: &mut Terms, mut input: Term, depth: usize) -> bool {
    if depth == 64 {
        return false;
    }
    let types = &checker.typed.types;
    loop {
        input = terms.root(input);
        match terms.shape(types, input) {
            Some(Shape::Reference(_, _, child)) => input = child,
            Some(Shape::Aggregate(def, _, _, arguments)) => {
                if checker.graph.def(def).site.is_some() {
                    return true;
                }
                if !checker
                    .graph
                    .policy_flag(def, crate::names::api_policy::FUNDAMENTAL)
                {
                    return false;
                }
                let len = terms.item_arguments(types, input, arguments).len();
                return (0..len).any(|index| {
                    let argument = terms.item_arguments(types, input, arguments)[index];
                    matches!(argument, Argument::Type(child)
                        if is_local_input(checker, terms, child, depth + 1))
                });
            }
            Some(Shape::Object(..)) | None => {
                return object_principal(types, terms, input)
                    .is_some_and(|def| checker.graph.def(def).site.is_some());
            }
            _ => return false,
        }
    }
}

fn could_be_downstream_local(
    checker: &Checker<'_>,
    terms: &mut Terms,
    mut input: Term,
    depth: usize,
) -> bool {
    if depth == 64 {
        return true;
    }
    let types = &checker.typed.types;
    loop {
        input = terms.root(input);
        match terms.shape(types, input) {
            Some(Shape::Reference(_, _, referent)) => input = referent,
            // Substitution can change a trait object's arguments, never
            // the crate owning its principal.
            None => return !terms.is_deferred_object(input),
            Some(Shape::Parameter(..) | Shape::Projection(..) | Shape::Opaque(..)) => {
                return true;
            }
            Some(Shape::Aggregate(def, _, _, arguments))
                if checker
                    .graph
                    .policy_flag(def, crate::names::api_policy::FUNDAMENTAL) =>
            {
                let len = terms.item_arguments(types, input, arguments).len();
                return (0..len).any(|index| {
                    let argument = terms.item_arguments(types, input, arguments)[index];
                    matches!(argument, Argument::Type(child) if could_be_downstream_local(checker, terms, child, depth + 1))
                });
            }
            _ => return false,
        }
    }
}
