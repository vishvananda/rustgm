use super::{
    Application, Argument, Assumptions, CLONE, COPY, Checker, ConditionSite, Conditions,
    ConstArgument, DefId, DeferredProjection, Failure, Goal, GoalOrigin, HashSet, Head, NonZeroU32,
    Outcome, Predicate, Region, Relation, Result, Shape, Site, Term, Terms, TraitProof, TypeId,
    TypedCrate, Types, cap_holds, complete_projection_arguments, instantiate_with_projections,
    parameter_capabilities, regions, replace_region, resolve_condition_type,
    retain_condition_shape, retain_outlives_shape,
};

use crate::names::types::declarations::traits::ProofContext;

enum PremiseInference {
    Unchanged,
    Pending,
    Inferred,
}

// Prove independent marker conditions before ordinary premises on the
// same marker impl. Preserve source order within each group and skip
// allocation altogether for other impls.
fn premise_order(
    checker: &Checker<'_>,
    owner: DefId,
    site: &ConditionSite<'_>,
) -> impl Iterator<Item = usize> + use<> {
    let predicates = checker.owner_predicates(owner);
    let mut ordered = Vec::new();
    if predicates.len() > 1
        && let ConditionSite::Implementation { goal, .. } = site
        && checker.is_auto_trait(goal.definition)
    {
        ordered.extend(0..predicates.len());
        ordered.sort_by_key(|&index| {
            !matches!(predicates[index].1, Predicate::Trait(app) if checker.is_auto_trait(app.definition))
        });
    }
    let rest = ordered.len()..predicates.len();
    ordered.into_iter().chain(rest)
}

impl TraitProof {
    pub(super) fn check_conditions(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        (owner, mut condition_site): (DefId, ConditionSite<'_>),
        lifetimes: &[Region],
        arguments: &mut [Argument],
    ) -> Result<Conditions> {
        let mut proved = Vec::new();
        let mut complete = match self.deduce_associated_parameters(
            (checker, source, terms),
            assumptions,
            owner,
            lifetimes,
            arguments,
            Some(&mut proved),
        )? {
            Conditions::Complete => true,
            Conditions::Pending => false,
            rejected => return Ok(rejected),
        };
        let inspect_conditions = checker.listing.semantics
            && self.next_witness.is_some()
            && !matches!(condition_site, ConditionSite::ProjectionPremises);
        let mut condition_types = regions::substitute::Substituter::default();
        let recursive = match condition_site {
            ConditionSite::Implementation { goal, .. } if inspect_conditions && self.depth == 1 => {
                Some(goal)
            }
            _ => None,
        };
        let mut retain_recursive_shape = recursive.is_some();
        let mut sibling_equalities = self.equalities.len();
        let len = checker.owner_predicates(owner).len();
        if !Self::infer_condition_inputs(
            (checker, source, terms),
            assumptions,
            (owner, lifetimes, arguments),
        )? {
            return Ok(Conditions::Rejected(None));
        }
        let open_before = Self::open_argument_count(terms, arguments);
        proved.sort_unstable();
        for index in premise_order(checker, owner, &condition_site) {
            let (_, predicate) = checker.owner_predicates(owner)[index];
            if let Predicate::Trait(required) = predicate {
                if proved.binary_search(&u32::try_from(index)?).is_ok() {
                    continue;
                }
                let sibling = recursive.filter(|goal| required.definition == goal.definition);
                if retain_recursive_shape && let Some(goal) = sibling {
                    retain_recursive_shape = false;
                    // One walk retains the shape of the recursive input and
                    // its children while the proof keeps their exact regions.
                    if let Some(ty) = terms.root(goal.subject).concrete()
                        && checker.typed.types.has_regions(ty)
                    {
                        let scratch = self.projection_regions.get_or_insert_with(Box::default);
                        // Candidate transactions can rewind the type table.
                        // Reuse its buffers across goals with a fresh memo.
                        scratch.reset();
                        retain_condition_shape(&mut checker.typed.types, scratch, ty);
                    }
                }
                let equalities = self.equalities.len();
                // A lookup without witnesses can leave a higher-ranked
                // premise pending even after all arguments are known.
                // A later callable may require its associated type, as
                // flat_map's callback requires a filtered iterator's Item.
                let partial = required.contains_projection(&checker.typed.types)
                    && (!complete && self.next_witness.is_none() && !self.selecting_instance
                        || !complete_projection_arguments(checker, source, terms, arguments)?);
                let required = if partial {
                    // Only the parameters used by projections must be known
                    // before the rest of this premise can guide inference.
                    let (required, status) = self.instantiate_partial_premise(
                        checker,
                        source,
                        terms,
                        assumptions,
                        required,
                        (owner, lifetimes, arguments, &mut complete),
                    )?;
                    match status {
                        Some(true) => required,
                        Some(false) => {
                            complete = false;
                            continue;
                        }
                        None => return Ok(Conditions::Rejected(None)),
                    }
                } else {
                    let Some(goal) = self.instantiate_premise(
                        (checker, source, terms),
                        required,
                        (owner, lifetimes, arguments),
                    )?
                    else {
                        complete = false;
                        continue;
                    };
                    goal
                };
                if sibling.is_none() {
                    self.equalities[sibling_equalities..equalities].reverse();
                }
                let outcome = if matches!(condition_site, ConditionSite::InherentConstant) {
                    self.retain_inherent_premise(checker, source, terms, assumptions, &required)?
                } else {
                    self.check_premise(checker, source, terms, assumptions, &required)?
                };
                let Some(ready) = outcome else {
                    return Ok(Conditions::Rejected(None));
                };
                complete &= ready;
                if sibling.is_some() {
                    self.equalities[equalities..].reverse();
                } else {
                    sibling_equalities = self.equalities.len();
                }
            }
        }
        // Report completed sibling proofs in stack order. Their witness
        // slots and each child's own equation order remain unchanged.
        self.equalities[sibling_equalities..].reverse();
        match self.settle_and_infer_condition_arguments(
            (checker, source, terms),
            assumptions,
            (owner, lifetimes, arguments),
            open_before,
            inspect_conditions.then_some(&mut condition_types),
        )? {
            Conditions::Complete => {}
            Conditions::Pending => complete = false,
            rejected => return Ok(rejected),
        }
        let environment = (owner, lifetimes, &*arguments);
        let mut frame = None;
        for index in 0..len {
            let (_, predicate) = checker.owner_predicates(owner)[index];
            match predicate {
                Predicate::Trait(_) => {}
                Predicate::ForAll(id) => {
                    if !complete {
                        return self.check_pending_quantified_premises(
                            (checker, source, terms),
                            assumptions,
                            (&condition_site, index),
                            environment,
                            &mut condition_types,
                        );
                    }
                    let result = self.check_condition_clause(
                        (checker, source, terms),
                        assumptions,
                        id,
                        environment,
                        (&mut condition_site, &mut frame),
                    )?;
                    match result {
                        Conditions::Complete => {}
                        outcome => return Ok(outcome),
                    }
                }
                Predicate::Capability(ty, cap, _) => {
                    match resolve_condition_type(checker, source, terms, ty, environment)? {
                        Some(ty) => {
                            let missing = |types: &Types, ty| {
                                (!cap_holds(types, assumptions, ty, cap)).then_some(cap)
                            };
                            if let Conditions::Rejected(capability) =
                                self.check_capabilities(checker, source, assumptions, ty, missing)?
                            {
                                return Ok(Conditions::Rejected(capability));
                            }
                            if inspect_conditions && cap != regions::Capability::Sized {
                                retain_condition_shape(
                                    &mut checker.typed.types,
                                    &mut condition_types,
                                    ty,
                                );
                            }
                        }
                        None => complete = false,
                    }
                }
                Predicate::Type(ty, region) => {
                    complete &= self.record_condition_outlives(
                        (checker, source, terms),
                        assumptions,
                        (ty, region),
                        environment,
                        inspect_conditions.then_some(&mut condition_types),
                    )?;
                }
                Predicate::Region(left, right) => {
                    self.requirements.push(Predicate::Region(
                        replace_region(left, lifetimes),
                        replace_region(right, lifetimes),
                    ));
                }
                Predicate::WellFormed(_) => self.requirements.push(predicate),
                Predicate::ProjectionEq(left, right) => {
                    if !complete && checker.is_call_output(left) {
                        return Ok(Conditions::Pending);
                    }
                    let mut known = [left, right];
                    for ty in &mut known {
                        let Some(value) =
                            resolve_condition_type(checker, source, terms, *ty, environment)?
                        else {
                            return Ok(Conditions::Pending);
                        };
                        *ty = value;
                    }
                    match self.compare_condition_results(
                        checker,
                        source,
                        assumptions,
                        known,
                        complete,
                    )? {
                        Conditions::Complete => {}
                        Conditions::Pending => complete = false,
                        outcome => return Ok(outcome),
                    }
                }
            }
        }
        Ok(if complete {
            Conditions::Complete
        } else {
            Conditions::Pending
        })
    }

    fn check_pending_quantified_premises(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        (condition_site, start): (&ConditionSite<'_>, usize),
        environment: (DefId, &[Region], &[Argument]),
        substitute: &mut regions::substitute::Substituter,
    ) -> Result<Conditions> {
        let (owner, _, _) = environment;
        let len = checker.owner_predicates(owner).len();
        let (lookup, probing, allow_inference) = match *condition_site {
            ConditionSite::Implementation { goal, probing, .. } => {
                let lookup = matches!(goal.origin, Some(GoalOrigin::MethodProbe));
                (lookup, probing, !probing && !lookup && checker.for_lowir)
            }
            ConditionSite::ProjectionPremises => (false, false, checker.for_lowir),
            _ => return Ok(Conditions::Pending),
        };
        for index in start..len {
            let Predicate::ForAll(id) = checker.owner_predicates(owner)[index].1 else {
                continue;
            };
            if matches!(condition_site, ConditionSite::Implementation { .. })
                && self.impossible_pending_premise(
                    (checker, source, terms),
                    assumptions,
                    (id, lookup, probing),
                    environment,
                    substitute,
                )?
            {
                return Ok(Conditions::Rejected(None));
            }
            if allow_inference {
                self.infer_pending_quantified_premise(
                    (checker, source, terms),
                    assumptions,
                    id,
                    environment,
                    substitute,
                )?;
            }
        }
        Ok(Conditions::Pending)
    }

    // A higher-ranked premise such as `for<'a> &'a T: Trait<'a, U>` may be the
    // only constraint determining an open impl parameter `U` (for example in
    // `IntoDynElement`). Open its bound lifetimes with fresh sentinels to infer
    // non-escaping type or const bindings while keeping the full higher-ranked
    // proof pending until all impl arguments settle.
    fn infer_pending_quantified_premise(
        &self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        id: regions::quantified::Id,
        (owner, lifetimes, arguments): (DefId, &[Region], &[Argument]),
        substitute: &mut regions::substitute::Substituter,
    ) -> Result<()> {
        let mut clause = checker.typed.quantified(id);
        if clause.regions == 0 || !matches!(clause.predicate, Predicate::Trait(_)) {
            return Ok(());
        }
        let mut walk = regions::types::Walk::default();
        let Some(sentinel) = Self::quantified_inference_sentinel(
            &checker.typed,
            terms,
            &mut walk,
            (self.next_witness, lifetimes, arguments),
            clause.regions,
        ) else {
            return Ok(());
        };
        let mut inline = [Region::Erased; 4];
        let mut wide = Vec::new();
        let opened_regions = if (clause.regions as usize) <= inline.len() {
            &mut inline[..clause.regions as usize]
        } else {
            wide.resize(clause.regions as usize, Region::Erased);
            wide.as_mut_slice()
        };
        for (slot, offset) in opened_regions.iter_mut().zip(0..clause.regions) {
            let Some(slot_id) = sentinel.checked_add(offset).and_then(NonZeroU32::new) else {
                return Ok(());
            };
            *slot = Region::Pending(slot_id);
        }
        let mark = terms.checkpoint();
        let types_mark = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let result = (|| -> Result<bool> {
            clause.substitute_outer(&mut checker.typed.types, substitute, lifetimes);
            let Predicate::Trait(opened) =
                clause.open(&mut checker.typed.types, substitute, opened_regions)
            else {
                return Ok(false);
            };
            let mut solver = Self {
                depth: self.depth.saturating_add(1),
                ..Self::default()
            };
            let has_projection = opened.contains_projection(&checker.typed.types);
            let mut projections = Vec::new();
            let mut goal = instantiate_with_projections(
                checker,
                source,
                terms,
                opened,
                Some(owner),
                (&[], arguments),
                (None, has_projection.then_some(&mut projections)),
            )?;
            let collected = !projections.is_empty();
            if collected
                && !solver.normalize_quantified_inference_projections(
                    (checker, source, terms),
                    assumptions,
                    projections,
                    (sentinel, None, &mut walk),
                )?
            {
                return Ok(false);
            }
            if has_projection
                && !Self::normalize_quantified_inference_goal(
                    (checker, source, terms),
                    assumptions,
                    (opened, &mut goal),
                    (sentinel, collected, &mut solver, &mut walk),
                )?
            {
                return Ok(false);
            }
            if goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(source, failure.message()))?
                .is_some()
            {
                return Ok(false);
            }
            let outcome = solver.prove(checker, source, terms, assumptions, &goal, None)?;
            Ok(matches!(outcome, Outcome::Proven(_) | Outcome::Partial)
                && !terms.preserves_bindings(&mark)
                && !Self::arguments_contain_sentinel(
                    &checker.typed,
                    terms,
                    &mut walk,
                    arguments,
                    sentinel,
                ))
        })();
        let keep = matches!(result, Ok(true));
        terms.resolve_checkpoint(mark, keep);
        if !keep && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types_mark);
        }
        result?;
        Ok(())
    }

    pub(in crate::names::types) fn normalize_quantified_inference_projections(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        projections: Vec<DeferredProjection>,
        (sentinel, end_witness, walk): (u32, Option<NonZeroU32>, &mut regions::types::Walk),
    ) -> Result<bool> {
        for request in projections {
            if request.depth != 0 {
                return Ok(false);
            }
            let goal = Goal {
                definition: checker.typed.types.declaring_trait(request.member),
                subject: request.subject,
                lifetimes: request.regions,
                arguments: request.arguments,
                assumption_only: false,
                origin: None,
            };
            let Some(application) = goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(source, failure.message()))?
            else {
                return Ok(false);
            };
            let projection = if let Some(family) = request.family.as_deref() {
                let Some(family) = family
                    .resolve(&mut checker.typed.types, terms)
                    .map_err(|failure| checker.error(source, failure.message()))?
                else {
                    return Ok(false);
                };
                checker.family_projection(request.member, application, family)
            } else {
                checker
                    .typed
                    .types
                    .intern(application.projection(request.member))
            };
            if checker.typed.types.has_regions(projection)
                && (walk.any_free_region(
                    &checker.typed,
                    projection,
                    |region| matches!(region, Region::Pending(id) if id.get() >= sentinel),
                ) || walk.exhausted)
            {
                return Ok(false);
            }
            let normalized = if let Some(end_witness) = end_witness {
                self.start_body();
                self.normalize_required_type(
                    checker,
                    source,
                    assumptions,
                    projection,
                    (end_witness, None, 0),
                )?
            } else {
                self.normalize_constraint_type(checker, source, assumptions, projection)?
            };
            match terms.relate(
                &checker.typed.types,
                request.result,
                normalized.into(),
                Relation::TraitEqual,
                true,
            ) {
                Ok(()) => {}
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(_) => return Ok(false),
            }
        }
        Ok(true)
    }

    fn normalize_quantified_inference_goal(
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        (opened, goal): (Application, &mut Goal),
        (sentinel, collected, solver, walk): (u32, bool, &mut Self, &mut regions::types::Walk),
    ) -> Result<bool> {
        let mut normalize = |checker: &mut Checker<'_>,
                             terms: &mut Terms,
                             solver: &mut Self,
                             template: TypeId,
                             term: &mut Term|
         -> Result<bool> {
            let template_projected = checker.typed.types.contains_projection(template);
            if collected && (!template_projected || checker.typed.types.has_parameters(template)) {
                return Ok(true);
            }
            let Some(ty) = terms
                .finish_known(&mut checker.typed.types, *term)
                .map_err(|failure| checker.error(source, failure.message()))?
            else {
                return Ok(!template_projected);
            };
            if !checker.typed.types.contains_projection(ty) {
                *term = ty.into();
                return Ok(true);
            }
            if checker.typed.types.has_regions(ty)
                && (walk.any_free_region(
                    &checker.typed,
                    ty,
                    |region| matches!(region, Region::Pending(id) if id.get() >= sentinel),
                ) || walk.exhausted)
            {
                return Ok(false);
            }
            let normalized = solver.normalize_constraint_type(checker, source, assumptions, ty)?;
            *term = normalized.into();
            Ok(true)
        };
        if !normalize(checker, terms, solver, opened.subject, &mut goal.subject)? {
            return Ok(false);
        }
        let templates = checker.typed.types.arguments.get(opened.arguments).to_vec();
        for (template, argument) in templates.into_iter().zip(&mut goal.arguments) {
            if let (Argument::Type(template), Argument::Type(ty)) = (template, argument)
                && !normalize(checker, terms, solver, template.resolved_type()?, ty)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn quantified_inference_sentinel(
        typed: &TypedCrate,
        terms: &Terms,
        walk: &mut regions::types::Walk,
        (witness, lifetimes, arguments): (Option<NonZeroU32>, &[Region], &[Argument]),
        count: u32,
    ) -> Option<u32> {
        const SENTINEL_BASE: u32 = 0x4000_0000;
        let mut max_pending = witness.map_or(0, NonZeroU32::get);
        for &region in lifetimes {
            if let Region::Pending(id) = region {
                max_pending = max_pending.max(id.get());
            }
        }
        let exhausted =
            Self::visit_argument_regions(typed, terms, walk, arguments, &mut |region| {
                if let Region::Pending(id) = region {
                    max_pending = max_pending.max(id.get());
                }
                false
            });
        if exhausted {
            return None;
        }
        let sentinel = max_pending.checked_add(1)?.max(SENTINEL_BASE);
        sentinel.checked_add(count)?;
        Some(sentinel)
    }

    pub(in crate::names::types) fn arguments_contain_sentinel(
        typed: &TypedCrate,
        terms: &Terms,
        walk: &mut regions::types::Walk,
        actuals: &[Argument],
        sentinel: u32,
    ) -> bool {
        // Speculative quantified inference runs without body witnesses, so a
        // higher-ranked callable opens its late-bound lifetimes to
        // `Region::Erased`. Never commit erased or sentinel regions into the
        // caller's open inference variables.
        Self::visit_argument_regions(typed, terms, walk, actuals, &mut |region| {
            region == Region::Erased
                || matches!(region, Region::Pending(id) if id.get() >= sentinel)
        })
    }

    fn visit_argument_regions(
        typed: &TypedCrate,
        terms: &Terms,
        walk: &mut regions::types::Walk,
        actuals: &[Argument],
        visit: &mut impl FnMut(Region) -> bool,
    ) -> bool {
        let mut work: Vec<Term> = actuals
            .iter()
            .filter_map(|argument| match *argument {
                Argument::Type(ty) => Some(ty),
                Argument::Const(_) => None,
            })
            .collect();
        let mut seen = HashSet::default();
        let push_type_args = |work: &mut Vec<Term>, arguments: &[Argument]| {
            for argument in arguments {
                if let Argument::Type(ty) = *argument {
                    work.push(ty);
                }
            }
        };
        let store = &typed.types;
        while let Some(term) = work.pop() {
            let term = terms.find_root(term);
            if !seen.insert(term) {
                continue;
            }
            if let Some(ty) = term.concrete() {
                if store.has_regions(ty)
                    && (walk.any_free_region(typed, ty, &mut *visit) || walk.exhausted)
                {
                    return true;
                }
                continue;
            }
            if let Some(bounds) = terms.object_bound_terms(store, term) {
                for (bound, arguments) in bounds {
                    if let Some(inputs) = bound.inputs()
                        && store
                            .region_lists
                            .get(inputs.lifetimes)
                            .iter()
                            .copied()
                            .any(&mut *visit)
                    {
                        return true;
                    }
                    if let crate::names::types::store::ObjectBound::SelfOutlives(region) = bound
                        && visit(region)
                    {
                        return true;
                    }
                    if let Some(result) = bound.result() {
                        work.push(result);
                    }
                    push_type_args(&mut work, arguments);
                }
                continue;
            }
            let Some(shape) = terms.shape(store, term) else {
                continue;
            };
            match shape {
                Shape::Reference(_, region, referent) => {
                    if visit(region) {
                        return true;
                    }
                    work.push(referent);
                }
                Shape::Aggregate(_, _, regions, args)
                | Shape::Opaque(_, _, regions, args)
                | Shape::Future(_, regions, args) => {
                    if store
                        .region_lists
                        .get(regions)
                        .iter()
                        .copied()
                        .any(&mut *visit)
                    {
                        return true;
                    }
                    push_type_args(&mut work, terms.item_arguments(store, term, args));
                }
                Shape::Item(_, signature, args, regions) => {
                    if store
                        .region_lists
                        .get(regions)
                        .iter()
                        .copied()
                        .any(&mut *visit)
                    {
                        return true;
                    }
                    work.push(signature);
                    push_type_args(&mut work, terms.item_arguments(store, term, args));
                }
                Shape::Closure(_, signature, args, environment) => {
                    work.push(signature);
                    work.push(environment);
                    push_type_args(&mut work, terms.item_arguments(store, term, args));
                }
                Shape::Generator(_, signature, args) => {
                    work.push(signature);
                    push_type_args(&mut work, terms.item_arguments(store, term, args));
                }
                Shape::Coroutine(_, args) => {
                    push_type_args(&mut work, terms.item_arguments(store, term, args));
                }
                Shape::Projection(_, subject, regions, args) => {
                    let (family_regions, family_args) = store.arguments.family_arguments(args);
                    if store
                        .region_lists
                        .get(regions)
                        .iter()
                        .copied()
                        .any(&mut *visit)
                        || store
                            .region_lists
                            .get(family_regions)
                            .iter()
                            .copied()
                            .any(&mut *visit)
                    {
                        return true;
                    }
                    work.push(subject);
                    push_type_args(&mut work, terms.item_arguments(store, term, args));
                    push_type_args(&mut work, store.arguments.get(family_args));
                }
                Shape::Tuple(list) => {
                    for index in 0..terms.list_len(store, term, list) {
                        work.push(terms.list_child(store, term, list, index));
                    }
                }
                Shape::Function {
                    parameters, result, ..
                } => {
                    work.push(result);
                    for index in 0..terms.list_len(store, term, parameters) {
                        work.push(terms.list_child(store, term, parameters, index));
                    }
                }
                Shape::Array(child, _)
                | Shape::DependentArray(child, _)
                | Shape::Pattern(child, _)
                | Shape::Slice(child)
                | Shape::Pointer(_, child) => {
                    work.push(child);
                }
                Shape::Never
                | Shape::Foreign(_)
                | Shape::Primitive(_)
                | Shape::Parameter(..)
                | Shape::Object(..) => {}
            }
        }
        false
    }

    // A missing trait on a fixed receiver can rule out an impl even
    // before all its arguments are known. Restrict speculative proof
    // with a fixed lifetime to lookup, which discards its substitutions
    // and region requirements. Use the index alone during dispatch.
    fn impossible_pending_premise(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        (id, mut lookup, probing): (regions::quantified::Id, bool, bool),
        (owner, lifetimes, arguments): (DefId, &[Region], &[Argument]),
        substitute: &mut regions::substitute::Substituter,
    ) -> Result<bool> {
        let clause = checker.typed.quantified(id);
        let Predicate::Trait(application) = clause.predicate else {
            return Ok(false);
        };
        let definition = application.definition;
        let types = &checker.typed.types;
        // A literal, tuple or nominal receiver has a fixed outer shape
        // even when other inputs remain open. An impossible call bound
        // can already rule out a competing blanket impl.
        if checker.graph.source_call_trait(definition)
            && let Shape::Parameter(parameter, _) = types.get(application.subject)
            && let Some(Argument::Type(subject)) =
                checker.generics.argument(owner, arguments, parameter)
            && let subject = terms.find_root(subject)
            && let Some(shape) = terms.shape(types, subject)
        {
            // A reference can implement the call traits through a
            // forwarding impl. Check that premise before retaining a
            // competing blanket impl whose other arguments are open.
            lookup |= probing && matches!(shape, Shape::Reference(..));
            if let Shape::Closure(_, signature, ..) = shape
                && let signature = terms.find_root(signature)
                && let Some(Shape::Function { parameters, .. }) = terms.shape(types, signature)
                && let [Argument::Type(tuple)] = types.arguments.get(application.arguments)
                && let Shape::Tuple(required) = types.get(tuple.resolved_type()?)
            {
                // The closure's capture type can depend on this very
                // selection. Its declared input count and rigid parameter
                // types already exclude incompatible higher-ranked bounds.
                let expected = types.lists.get(required);
                if terms.list_len(types, signature, parameters) != expected.len()
                    || expected.iter().enumerate().any(|(index, &ty)| {
                        let input = terms.list_child(types, signature, parameters, index);
                        matches!(types.get(ty), Shape::Reference(..))
                            && matches!(
                                terms.shape(types, terms.find_root(input)),
                                Some(
                                    Shape::Parameter(..)
                                        | Shape::Primitive(_)
                                        | Shape::Aggregate(..)
                                        | Shape::Tuple(_)
                                )
                            )
                    })
                {
                    return Ok(true);
                }
            }
            if matches!(shape, Shape::Aggregate(..) | Shape::Tuple(_))
                || matches!(shape, Shape::Primitive(_)) && subject.concrete().is_some()
            {
                let head = Head::of_shape(types, subject, shape);
                if !assumptions.has_quantified_trait(definition)
                    && !assumptions.matching(definition).iter().any(|premise| {
                        Head::of(types, premise.subject) == head
                            || types.contains_projection(premise.subject)
                    })
                {
                    if checker.metadata_work.is_some() {
                        checker.demand_impls_for_shape(source, definition, Some(shape))?;
                    }
                    if !checker.indexed_candidate(definition, head) {
                        return Ok(true);
                    }
                }
            }
        }
        if !lookup || application.contains_projection(&checker.typed.types) {
            return Ok(false);
        }
        let Predicate::Trait(instance) =
            clause.static_instance(&mut checker.typed.types, substitute, lifetimes)
        else {
            return Ok(false);
        };
        let required = self.instantiate(
            (checker, source, terms),
            instance,
            Some(owner),
            &[],
            arguments,
        )?;
        // Method lookup can also try &Container<_> before the
        // container's own mutable method. Its unknown element cannot
        // make the container callable. Probe the forwarding impl on
        // this shape in the same transaction as a concrete reference.
        let subject = terms.find_root(required.subject);
        let types = &checker.typed.types;
        let forwarding = checker.graph.source_call_trait(definition)
            && matches!(terms.shape(types, subject), Some(Shape::Reference(_, _, inner))
                if matches!(terms.shape(types, terms.find_root(inner)), Some(Shape::Aggregate(..))));
        Ok((subject.concrete().is_some() || forwarding)
            && self
                .check_premise(checker, source, terms, assumptions, &required)?
                .is_none())
    }

    fn instantiate_premise(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        required: Application,
        (owner, lifetimes, arguments): (DefId, &[Region], &[Argument]),
    ) -> Result<Option<Goal>> {
        let goal = self.instantiate(
            (checker, source, terms),
            required,
            Some(owner),
            lifetimes,
            arguments,
        )?;
        if !checker.for_lowir
            || self.selecting_instance
            || checker.graph.call_trait(required.definition).is_none()
        {
            return Ok(Some(goal));
        }
        match Self::infer_item_premise(checker, source, terms, &goal)? {
            PremiseInference::Pending => Ok(None),
            PremiseInference::Unchanged => Ok(Some(goal)),
            // A newly inferred argument belongs to the caller.
            // Reinsert it under the callable's binder.
            PremiseInference::Inferred => self
                .instantiate(
                    (checker, source, terms),
                    required,
                    Some(owner),
                    lifetimes,
                    arguments,
                )
                .map(Some),
        }
    }

    pub(super) fn open_dispatched_aggregate_referents(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        signature: super::Term,
        required: super::Term,
    ) -> std::result::Result<(), super::Failure> {
        let Some((dispatch_input, _, dispatch_region)) = terms.dispatch_borrow else {
            return Ok(());
        };
        let dispatch_input = terms.find_root(dispatch_input);
        let (
            Some(Shape::Function {
                binders,
                parameters: actual_parameters,
                ..
            }),
            Some(Shape::Function {
                binders: needed,
                parameters,
                ..
            }),
        ) = (
            terms.shape(&checker.typed.types, terms.find_root(signature)),
            terms.shape(&checker.typed.types, terms.find_root(required)),
        )
        else {
            return Ok(());
        };
        if binders <= needed {
            return Ok(());
        }
        let parameter_count = terms.list_len(&checker.typed.types, required, parameters);
        let actual_count = terms.list_len(&checker.typed.types, signature, actual_parameters);
        for index in 0..parameter_count.min(actual_count) {
            let input = terms.list_child(&checker.typed.types, required, parameters, index);
            let Some(Shape::Reference(req_mut, _, req_referent)) =
                terms.shape(&checker.typed.types, input)
            else {
                continue;
            };
            let req_referent = terms.find_root(req_referent);
            if req_referent != dispatch_input || terms.variable_class(req_referent).is_none() {
                continue;
            }
            let actual_param =
                terms.list_child(&checker.typed.types, signature, actual_parameters, index);
            let Some(Shape::Reference(act_mut, act_ref_region, act_referent)) =
                terms.shape(&checker.typed.types, actual_param)
            else {
                continue;
            };
            if act_mut != req_mut {
                continue;
            }
            let Some(actual_ty) = terms.find_root(act_referent).concrete() else {
                continue;
            };
            if !checker.typed.types.has_regions(actual_ty)
                || !matches!(checker.typed.types.get(actual_ty), Shape::Aggregate(..))
            {
                continue;
            }
            let mut walk = regions::types::Walk::default();
            let mut target = None;
            let mut valid = true;
            for &region in &walk.summary(&checker.typed, actual_ty).free {
                if region == act_ref_region {
                    valid = false;
                    break;
                }
                if let Region::Bound { depth: 0, index } = region {
                    if target.is_some_and(|prior| prior != index) {
                        valid = false;
                        break;
                    }
                    target = Some(index);
                }
            }
            if valid
                && !walk.exhausted
                && let Some(target_index) = target
            {
                let opened = regions::substitute::Substituter::default().rewrite(
                    &mut checker.typed.types,
                    actual_ty,
                    0,
                    &|region, nesting| match region {
                        Region::Bound { depth, index }
                            if depth == nesting && index == target_index =>
                        {
                            dispatch_region
                        }
                        Region::Bound { depth, index } if depth > nesting => Region::Bound {
                            depth: depth - 1,
                            index,
                        },
                        other => other,
                    },
                );
                terms.relate(
                    &checker.typed.types,
                    req_referent,
                    opened.into(),
                    super::Relation::TraitEqual,
                    true,
                )?;
            }
        }
        Ok(())
    }

    // A call-trait premise may be the first constraint on an impl's
    // output parameter. Wait for its input before choosing which of a
    // more general function item's lifetimes belong to the caller.
    fn infer_item_premise(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
    ) -> Result<PremiseInference> {
        let [Argument::Type(required)] = goal.arguments[..] else {
            return Ok(PremiseInference::Unchanged);
        };
        let required = terms.find_root(required);
        if required.concrete().is_some() {
            return Ok(PremiseInference::Unchanged);
        }
        let Some(Shape::Item(_, signature, ..)) =
            terms.shape(&checker.typed.types, terms.find_root(goal.subject))
        else {
            return Ok(PremiseInference::Unchanged);
        };
        let Some(Shape::Function { binders, .. }) =
            terms.shape(&checker.typed.types, terms.find_root(signature))
        else {
            return Ok(PremiseInference::Unchanged);
        };
        let Some(Shape::Function {
            binders: needed,
            parameters,
            result,
            ..
        }) = terms.shape(&checker.typed.types, required)
        else {
            return Ok(PremiseInference::Unchanged);
        };
        if binders == needed && binders != 0 {
            let checkpoint = terms.checkpoint();
            let inference =
                Self::infer_item_referents(&mut checker.typed.types, terms, signature, required)
                    .and_then(|()| {
                        Self::infer_outer_item_result(
                            &mut checker.typed.types,
                            terms,
                            signature,
                            required,
                        )
                    });
            terms.resolve_checkpoint(checkpoint, inference.is_ok());
            match inference {
                Err(super::Failure::Budget) => {
                    return Err(checker.error(source, super::Failure::Budget.message()));
                }
                Ok(true) => return Ok(PremiseInference::Inferred),
                _ => {}
            }
        }
        if binders <= needed {
            return Ok(PremiseInference::Unchanged);
        }
        let parameter_count = terms.list_len(&checker.typed.types, required, parameters);
        for index in 0..parameter_count {
            let input = terms.list_child(&checker.typed.types, required, parameters, index);
            if terms
                .finish_known(&mut checker.typed.types, input)
                .map_err(|failure| checker.graph.type_diagnostic(source, failure.message()))?
                .is_none()
            {
                if terms.dispatch_borrow.is_none()
                    && terms.variable_class(terms.find_root(result)).is_none()
                {
                    return Ok(PremiseInference::Pending);
                }
                // An item taking &mut &'a [T] or &mut Input<'a> can fix an
                // independent output before the caller supplies its borrow.
                // Infer under the signature binders, leaving a bound lifetime
                // in the item until the caller provides a borrow.
                let checkpoint = terms.checkpoint();
                let inference =
                    Self::open_dispatched_aggregate_referents(checker, terms, signature, required)
                        .and_then(|()| {
                            terms.relate(
                                &checker.typed.types,
                                signature,
                                required,
                                super::Relation::CallableInference { inputs_only: false },
                                true,
                            )
                        });
                terms.resolve_checkpoint(checkpoint, inference.is_ok());
                if matches!(inference, Err(super::Failure::Budget)) {
                    return Err(checker.error(source, super::Failure::Budget.message()));
                }
                if inference.is_ok()
                    && terms
                        .finish_known(&mut checker.typed.types, input)
                        .map_err(|failure| {
                            checker.graph.type_diagnostic(source, failure.message())
                        })?
                        .is_some()
                {
                    continue;
                }
                return Ok(PremiseInference::Pending);
            }
        }
        if terms.find_root(result).concrete().is_none() {
            let checkpoint = terms.checkpoint();
            let inferred =
                terms.infer_callback_result(&mut checker.typed.types, signature, required);
            terms.resolve_checkpoint(checkpoint, inferred.is_ok());
            if matches!(inferred, Err(super::Failure::Budget)) {
                return Err(checker.error(source, super::Failure::Budget.message()));
            }
            if inferred.is_ok()
                && terms
                    .finish_known(&mut checker.typed.types, result)
                    .map_err(|failure| checker.graph.type_diagnostic(source, failure.message()))?
                    .is_some()
            {
                return Ok(PremiseInference::Inferred);
            }
        }
        Ok(PremiseInference::Unchanged)
    }

    fn infer_condition_inputs(
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        (owner, lifetimes, arguments): (DefId, &[Region], &mut [Argument]),
    ) -> Result<bool> {
        if !checker.for_lowir
            || checker.inspect_traits
            || !checker.has_associated_equations()
            || complete_projection_arguments(checker, source, terms, arguments)?
        {
            return Ok(true);
        }
        for index in 0..checker.owner_predicates(owner).len() {
            let (_, predicate) = checker.owner_predicates(owner)[index];
            if let Predicate::ProjectionEq(left, right) = predicate {
                // This impl can determine the captures of the very
                // closure supplying an input or returning its result.
                if !Self::infer_callback_signature(
                    (checker, source, terms),
                    (0, left, right),
                    (owner, lifetimes, arguments),
                    assumptions,
                )? {
                    return Ok(false);
                }
                Self::infer_open_condition_equation(
                    checker,
                    source,
                    terms,
                    assumptions,
                    [left, right],
                    (owner, lifetimes, arguments),
                )?;
            } else if let Predicate::ForAll(id) = predicate {
                let clause = checker.typed.quantified(id);
                if let Predicate::ProjectionEq(left, right) = clause.predicate
                    && !Self::infer_callback_signature(
                        (checker, source, terms),
                        (clause.regions, left, right),
                        (owner, lifetimes, arguments),
                        assumptions,
                    )?
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn record_condition_outlives(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        (ty, region): (TypeId, Region),
        environment: (DefId, &[Region], &[Argument]),
        condition_types: Option<&mut regions::substitute::Substituter>,
    ) -> Result<bool> {
        let Some(mut ty) = resolve_condition_type(checker, source, terms, ty, environment)? else {
            return Ok(false);
        };
        let region = replace_region(region, environment.1);
        if checker.typed.types.contains_projection(ty) {
            ty = self.normalize_constraint_type(checker, source, assumptions, ty)?;
        }
        if let Some(condition_types) = condition_types {
            retain_outlives_shape(&mut checker.typed.types, condition_types, ty, region);
        }
        self.requirements.push(Predicate::Type(ty, region));
        Ok(true)
    }

    fn open_argument_count(terms: &mut Terms, arguments: &[Argument]) -> usize {
        let mut open = 0;
        for &argument in arguments {
            let unresolved = match argument {
                Argument::Type(ty) => terms.find_root(ty).concrete().is_none(),
                Argument::Const(value) => {
                    matches!(terms.const_root(value), ConstArgument::Infer(_))
                }
            };
            open += usize::from(unresolved);
        }
        open
    }

    fn settle_and_infer_condition_arguments(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        (owner, lifetimes, arguments): (DefId, &[Region], &mut [Argument]),
        open_before: usize,
        mut condition_types: Option<&mut regions::substitute::Substituter>,
    ) -> Result<Conditions> {
        let first = self.settle_condition_arguments(
            (checker, source, terms),
            assumptions,
            owner,
            arguments,
            condition_types.as_deref_mut(),
        )?;
        if !matches!(first, Conditions::Pending)
            || Self::open_argument_count(terms, arguments) >= open_before
        {
            return Ok(first);
        }
        // A trait premise (such as `F: FnMut<(I,)>`) may have just fixed an
        // input parameter needed by a sibling projection equality (such as
        // `<F as FnOnce<(I,)>>::Output == Wrap<O>`). Re-run input inference
        // once before checking remaining conditions.
        let mark = terms.checkpoint();
        let compatible = Self::infer_condition_inputs(
            (checker, source, terms),
            assumptions,
            (owner, lifetimes, arguments),
        );
        let keep = matches!(compatible, Ok(true));
        let unchanged = keep && terms.preserves_bindings(&mark);
        terms.resolve_checkpoint(mark, keep);
        if !compatible? {
            return Ok(Conditions::Rejected(None));
        }
        if unchanged {
            return Ok(first);
        }
        self.settle_condition_arguments(
            (checker, source, terms),
            assumptions,
            owner,
            arguments,
            condition_types,
        )
    }

    fn settle_condition_arguments(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        owner: DefId,
        arguments: &mut [Argument],
        mut condition_types: Option<&mut regions::substitute::Substituter>,
    ) -> Result<Conditions> {
        let mut complete = true;
        for (index, argument) in arguments.iter_mut().enumerate() {
            let parameter =
                checker.generics.parameters[checker.generics.range(owner).start + index];
            if let Argument::Type(term) = *argument {
                let Some(ty) = terms
                    .finish_known(&mut checker.typed.types, term)
                    .map_err(|failure| checker.error(source, failure.message()))?
                else {
                    if !crate::names::types::declarations::receivers::possible_capabilities(
                        &checker.typed,
                        terms,
                        term,
                        parameter.sized,
                        parameter.required,
                        false,
                    ) {
                        return Ok(Conditions::Rejected(None));
                    }
                    complete = false;
                    continue;
                };
                let value_traits = parameter.required & (COPY | CLONE) != 0;
                if parameter.sized || value_traits {
                    let missing = |types: &Types, ty| {
                        parameter_capabilities(parameter)
                            .find(|&cap| !cap_holds(types, assumptions, ty, cap))
                    };
                    if let Conditions::Rejected(capability) =
                        self.check_capabilities(checker, source, assumptions, ty, missing)?
                        && (value_traits || !checker.sized_during_storage_normalization(ty))
                    {
                        return Ok(Conditions::Rejected(capability));
                    }
                }
                if let Some(condition_types) = &mut condition_types
                    && parameter.required & (COPY | CLONE) != 0
                {
                    retain_condition_shape(&mut checker.typed.types, condition_types, ty);
                }
                *argument = ty.into();
            } else if let Argument::Const(value) = argument {
                *value = terms.const_root(*value);
                complete &= !matches!(value, ConstArgument::Infer(_));
            }
        }
        Ok(if complete {
            Conditions::Complete
        } else {
            Conditions::Pending
        })
    }
}
