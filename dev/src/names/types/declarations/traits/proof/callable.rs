use super::{
    Application, Argument, Assumptions, CallTrait, Checker, Class, Conditions, DefId,
    DispatchEquation, Evidence, Failure, Goal, GoalOrigin, HashMap, HeaderMatch, List, Missing,
    NonZeroU32, Outcome, Predicate, Region, RegionOrigin, RegionUnit, Relation, Result, Shape,
    Site, Substitute, Term, Terms, TraitProof, TypeId, WitnessMode, cap_holds,
    has_previewable_result, regions, store, table_slot,
};

use crate::names::types::declarations::traits::ProofContext;

#[derive(Default)]
pub(super) struct CallOutputWork {
    terms: Terms,
    equation: DispatchEquation,
    comparison: Option<NonZeroU32>,
}

#[derive(Default)]
pub(super) struct CallableLookupWork {
    regions: regions::substitute::Substituter,
    arguments: super::super::generics::substitute::Scratch,
}

enum CallIo {
    Assumed,
    Selected,
}

impl TraitProof {
    pub(in crate::names::types) fn publish_goal_witnesses(
        &mut self,
        (checker, site, terms): ProofContext<'_, '_>,
        goal: &Goal,
        unit: &mut RegionUnit,
        closure: bool,
    ) {
        let origin = if matches!(goal.origin, Some(GoalOrigin::Quantified { .. })) {
            RegionOrigin::QuantifiedProof
        } else if closure
            && checker.for_lowir
            && self.opened_witnesses(unit.next)
            && (checker.graph.call_trait(goal.definition).is_some()
                || checker.graph.source_call_trait(goal.definition))
            && matches!(
                terms.shape(&checker.typed.types, terms.find_root(goal.subject)),
                Some(Shape::Item(..) | Shape::Closure(..) | Shape::Function { .. })
            )
        {
            // Opening a callback can infer a borrowed type argument of
            // the enclosing closure's result. Its caller can choose that
            // lifetime if the proof finds no borrow supplying it locally.
            RegionOrigin::ResultArgument
        } else {
            RegionOrigin::Inference
        };
        self.publish_witness_facts(site, unit, &mut checker.typed.regions, origin);
    }

    pub(super) fn check_callable_lookup_condition(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        id: regions::quantified::Id,
        (owner, captures, arguments): (DefId, &[Region], &[Argument]),
        work: &mut CallableLookupWork,
    ) -> Result<Option<Conditions>> {
        let clause = checker.typed.quantified(id);
        let (member, application) = match clause.predicate {
            Predicate::Trait(application)
                if checker.graph.call_trait(application.definition).is_some() =>
            {
                (None, application)
            }
            predicate if let Some(ty) = checker.call_output_predicate(predicate) => {
                let (member, application) = checker.projection_goal(ty);
                (Some(member), application)
            }
            _ => return Ok(None),
        };
        let types = &checker.typed.types;
        let [Argument::Type(input)] = types.arguments.get(application.arguments) else {
            unreachable!()
        };
        let input = input.resolved_type()?;
        if !matches!(types.get(input), Shape::Tuple(_)) || !captures.is_empty() {
            return Ok(None);
        }
        let generics = &checker.generics;
        let select = |def| generics.argument(owner, arguments, def);
        let Some(Argument::Type(subject)) = (match types.get(application.subject) {
            Shape::Parameter(def, _) => select(def),
            _ => Some(Argument::Type(application.subject.into())),
        }) else {
            return Ok(None);
        };
        let Some(subject) = terms.root(subject).concrete() else {
            return Ok(None);
        };
        if !matches!(types.get(subject), Shape::Function { .. } | Shape::Item(..)) {
            return Ok(None);
        }
        let rewrite = &mut work.regions;
        let first = self
            .next_witness
            .ok_or(Missing("next witness index"))?
            .get();
        let lifetimes = self.open_quantified_witnesses(checker, source, clause.regions)?;
        let slot = |region| {
            let Region::Pending(id) = region else {
                return None;
            };
            id.get()
                .checked_sub(first)
                .filter(|&index| index < clause.regions)
        };
        let opened = if member.is_none() {
            let mut clause = clause;
            clause.substitute_arguments(
                &mut checker.typed.types,
                terms,
                checker.graph,
                source,
                |def| checker.generics.argument(owner, arguments, def),
            )?;
            clause.open(&mut checker.typed.types, rewrite, &lifetimes)
        } else {
            let generics = &checker.generics;
            let substitute = Substitute::new(
                &mut checker.typed.types,
                terms,
                checker.graph,
                source,
                |def| generics.argument(owner, arguments, def),
            );
            clause.apply_projection_bound(substitute, &mut work.arguments, &lifetimes)?
        };
        let applied = match opened {
            Predicate::Trait(application) => application,
            Predicate::ProjectionEq(ty, _) | Predicate::Capability(ty, ..) => {
                checker.projection_goal(ty).1
            }
            _ => unreachable!(),
        };
        let types = &mut checker.typed.types;
        let static_subject = rewrite.callable_comparison_shape(types, subject);
        let [Argument::Type(input)] = types.arguments.get(applied.arguments) else {
            unreachable!()
        };
        let static_input = rewrite.rewrite(types, input.resolved_type()?, 0, &|region, _| {
            if slot(region).is_some() {
                Region::Static
            } else {
                region
            }
        });
        let result = match opened {
            Predicate::ProjectionEq(..) => {
                let types = &mut checker.typed.types;
                let arguments = types
                    .arguments
                    .intern(&[Argument::Type(static_input.into())]);
                types.intern(Shape::Projection(
                    member.ok_or(Missing("member"))?,
                    static_subject,
                    List::EMPTY,
                    arguments,
                ));
                let result =
                    self.check_opened_condition(checker, source, terms, assumptions, opened)?;
                regions::quantified::rewrite(
                    &mut checker.typed.types,
                    rewrite,
                    opened,
                    &|region, depth| {
                        slot(region).map_or(region, |index| Region::Bound { depth, index })
                    },
                );
                result
            }
            Predicate::Capability(ty, cap, _) => {
                let result = self
                    .select_call_output(checker, source, assumptions, ty)?
                    .unwrap_or(ty);
                if cap_holds(&checker.typed.types, assumptions, result, cap) {
                    Conditions::Complete
                } else {
                    Conditions::Rejected(None)
                }
            }
            _ => self.check_opened_condition(checker, source, terms, assumptions, opened)?,
        };
        if clause.regions != 0 {
            self.quantified_witnesses
                .as_mut()
                .ok_or(Missing("quantified witnesses"))?
                .depth -= 1;
        }
        Ok(Some(result))
    }

    pub(in crate::names::types) fn call_output_comparison(&self) -> Option<NonZeroU32> {
        self.call_output_work.as_ref()?.comparison
    }

    pub(in crate::names::types) fn open_assumed_call_output(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        application: Application,
        witness: NonZeroU32,
    ) -> Result<TypeId> {
        let member = checker
            .graph
            .callable_output_member()
            .ok_or(Missing("callable output member"))?;
        let projection = checker.typed.types.intern(Shape::Projection(
            member,
            application.subject,
            List::EMPTY,
            application.arguments,
        ));
        self.requirements.clear();
        self.equalities.clear();
        self.next_witness = Some(witness);
        self.start_quantified_witnesses(0);
        self.witness_mode = WitnessMode::Matched;
        let output = self
            .select_call_output(checker, source, assumptions, projection)?
            .unwrap_or(projection);
        if let Some(equation) = self.call_output_comparison() {
            let equation_slots = (self
                .next_witness
                .ok_or(Missing("next witness index"))?
                .get()
                - equation.get()) as usize;
            self.equalities.rotate_left(equation_slots);
        }
        Ok(output)
    }

    pub(in crate::names::types::declarations) fn check_call_result_bound(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        clause: regions::quantified::Clause,
        enclosing: u32,
        (lifetimes, substitute): (&mut Vec<Region>, &mut regions::substitute::Substituter),
    ) -> Result<()> {
        let Predicate::Capability(projection, ..) = clause.predicate else {
            unreachable!()
        };
        let (_, application) = checker.projection_goal(projection);
        self.requirements.clear();
        self.equalities.clear();
        let base = table_slot(enclosing)?;
        self.next_witness = Some(base);
        self.start_quantified_witnesses(0);
        if clause.regions == 0 {
            self.select_call_output(checker, source, assumptions, projection)?;
            return Ok(());
        }
        lifetimes.clear();
        self.enter_quantified_witnesses(checker, source, clause.regions)?;
        let end = base
            .checked_add(clause.regions)
            .ok_or(Missing("callable binder range"))?;
        lifetimes.extend(Region::pending_between(base, end));
        let receiver = regions::quantified::Clause {
            predicate: Predicate::Trait(application),
            ..clause
        };
        let Predicate::Trait(application) =
            receiver.open(&mut checker.typed.types, substitute, lifetimes)
        else {
            unreachable!()
        };
        let goal = Goal::from_application(&checker.typed.types, application);
        let matched = self.match_quantified_assumptions_with_witnesses(
            checker,
            source,
            &mut Terms::default(),
            assumptions,
            &goal,
            (Some(application), true),
        )?;
        if matched.is_none() {
            return Ok(());
        }
        lifetimes.clear();
        for _ in 0..clause.regions {
            lifetimes.push(self.witness_region(checker, source)?);
        }
        let Predicate::Capability(projection, ..) =
            clause.open(&mut checker.typed.types, substitute, lifetimes)
        else {
            unreachable!()
        };
        // The result capability belongs to the conditional declaration
        // environment even when its written equality names an unsized type.
        assumptions.dispatch_equation(
            checker,
            source,
            projection,
            &mut DispatchEquation::default(),
        )?;
        Ok(())
    }

    pub(super) fn select_call_output(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        projection: TypeId,
    ) -> Result<Option<TypeId>> {
        let mut work = self.call_output_work.take().unwrap_or_default();
        work.terms.reset();
        work.comparison = None;
        let result =
            self.select_call_output_with(checker, source, assumptions, projection, &mut work);
        self.call_output_work = Some(work);
        result
    }

    fn select_call_output_with(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        projection: TypeId,
        work: &mut CallOutputWork,
    ) -> Result<Option<TypeId>> {
        let (_, application) = checker.projection_goal(projection);
        if let Some(result) =
            assumptions.dispatch_equation(checker, source, projection, &mut work.equation)?
        {
            let goal = Goal::from_application(&checker.typed.types, application);
            let first = self.equalities.len();
            let matched = self.match_quantified_assumptions_with_witnesses(
                checker,
                source,
                &mut work.terms,
                assumptions,
                &goal,
                (Some(application), true),
            )?;
            if matched.is_some()
                && let Some(comparison) = self.next_witness
                && let Some((clause, bindings)) = work.equation.selected()
            {
                let premises = self.equalities.len() - first;
                self.retain_call_comparison(checker, source, clause, bindings)?;
                self.equalities[first..].rotate_left(premises);
                work.comparison = (self.next_witness != Some(comparison)).then_some(comparison);
            }
            return Ok(Some(result));
        }
        if let Some(result) = assumptions.equation_result(&checker.typed.types, projection) {
            return Ok(Some(result));
        }
        self.project_call_output(checker, source, &mut work.terms, assumptions, application)
    }

    pub(super) fn select_forwarded_call_output(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        (projection, application): (TypeId, Application),
    ) -> Result<Option<TypeId>> {
        if self.next_witness.is_none() || !assumptions.has_quantified_equations() {
            return Ok(None);
        }
        let mut work = self.call_output_work.take().unwrap_or_default();
        work.terms.reset();
        let result = self.select_forwarded_output(
            checker,
            source,
            assumptions,
            (projection, application),
            &mut work,
        );
        self.call_output_work = Some(work);
        result
    }

    fn select_forwarded_output(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        (projection, application): (TypeId, Application),
        work: &mut CallOutputWork,
    ) -> Result<Option<TypeId>> {
        let goal = Goal::from_application(&checker.typed.types, application);
        let first = self.equalities.len();
        let witness = self.next_witness;
        let mark = self.checkpoint_conditions();
        let checkpoint = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        // The same complete input application must select a caller premise.
        // Reuse its captured-region equalities without opening another
        // borrow. They remain obligations in the surrounding body proof.
        let matched = self.match_quantified_assumptions_with_witnesses(
            checker,
            source,
            &mut work.terms,
            assumptions,
            &goal,
            (Some(application), false),
        )?;
        if matched.is_some()
            && first != self.equalities.len()
            && let Some(result) = assumptions.forwarded_output_equation(
                checker,
                source,
                projection,
                &mut work.equation,
                &self.equalities[first..],
            )?
        {
            return Ok(Some(result));
        }
        self.equalities.truncate(first);
        self.restore_witnesses(witness);
        self.finish_condition_candidate(mark, false)?;
        if revision == checker.type_publication_revision() {
            checker.typed.types.rewind(checkpoint);
        }
        Ok(None)
    }

    pub(super) fn retain_call_comparison(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        clause: regions::quantified::Clause,
        bindings: &[Option<Region>],
    ) -> Result<()> {
        let mut inline = [Region::Static; 4];
        let mut overflow;
        let lifetimes = if let Some(lifetimes) = inline.get_mut(..bindings.len()) {
            lifetimes
        } else {
            overflow = vec![Region::Static; bindings.len()];
            &mut overflow
        };
        for (&actual, slot) in bindings.iter().zip(lifetimes.iter_mut()) {
            if let Some(actual) = actual {
                *slot = self.witness_region(checker, source)?;
                self.equalities.push((actual, *slot));
            }
        }
        let scratch = self.projection_regions.get_or_insert_with(Box::default);
        clause.open(&mut checker.typed.types, scratch, lifetimes);
        Ok(())
    }

    pub(super) fn open_call_trait_assumption(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        application: Application,
    ) -> Result<Application> {
        if checker.graph.call_trait(goal.definition).is_none()
            || !checker.for_lowir
                && self
                    .quantified_witnesses
                    .as_ref()
                    .is_none_or(|witnesses| witnesses.depth == 0)
        {
            return Ok(application);
        }
        let [Argument::Type(required)] = goal.arguments[..] else {
            unreachable!()
        };
        let types = &checker.typed.types;
        if !matches!(
            terms.shape(types, required),
            Some(Shape::Function { binders: 0, .. })
        ) {
            return Ok(application);
        }
        let [Argument::Type(signature)] = types.arguments.get(application.arguments) else {
            unreachable!()
        };
        let signature = signature.resolved_type()?;
        let Shape::Function { binders, .. } = types.get(signature) else {
            return Ok(application);
        };
        let (signature, captures) = if checker.for_lowir
            && self.next_witness.is_some()
            && terms.find_root(required).concrete().is_none()
            && types.has_regions(signature)
        {
            // The caller may infer a generic type from the signature's
            // inputs or output. Captured regions belong to the caller once
            // that inferred type is used outside the callable binder.
            self.open_captured_call_regions(checker, source, signature)?
        } else {
            (signature.into(), Vec::new())
        };
        if binders == 0 && captures.is_empty() {
            return Ok(application);
        }
        // Elision puts the premise's universal slots inside its signature.
        // Instantiate those slots in the same scope as the opened goal.
        let signature = if binders == 0 {
            signature
        } else {
            self.open_call_trait_signature(checker, source, signature.resolved_type()?, binders)?
        };
        self.equalities.extend(captures);
        let arguments = checker
            .typed
            .types
            .arguments
            .intern(&[Argument::Type(signature)]);
        Ok(Application {
            arguments,
            ..application
        })
    }

    pub(super) fn prove_call_trait(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        (subject, kind): (Term, CallTrait),
    ) -> Result<Outcome> {
        match capture_support(checker, terms, subject, kind) {
            Some(true) => {}
            Some(false) => return Ok(Outcome::Missing),
            None => return Ok(Outcome::Deferred),
        }
        let [Argument::Type(input)] = goal.arguments[..] else {
            unreachable!()
        };
        let input = terms.root(input);
        let required = match terms.shape(&checker.typed.types, input) {
            Some(Shape::Tuple(_)) => Self::call_tuple_signature(checker, terms, input).0,
            _ if checker.graph.call_trait(goal.definition).is_some() => input,
            None => return Ok(Outcome::Deferred),
            _ => return Ok(Outcome::Missing),
        };
        self.prove_call_signature(
            checker,
            source,
            terms,
            (assumptions, input != required),
            subject,
            required,
        )
    }

    pub(in crate::names::types::declarations::traits) fn project_call_output(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        application: Application,
    ) -> Result<Option<TypeId>> {
        let [Argument::Type(tuple)] = checker.typed.types.arguments.get(application.arguments)
        else {
            unreachable!()
        };
        let tuple = *tuple;
        if !matches!(
            terms.shape(&checker.typed.types, tuple),
            Some(Shape::Tuple(_))
        ) {
            return Ok(None);
        }
        let mut subject = application.subject;
        let mut kind = CallTrait::Once;
        while let Shape::Reference(mutable, _, referent) = checker.typed.types.get(subject) {
            let Some(forwarded) = kind.forwarded(mutable) else {
                return Ok(None);
            };
            kind = forwarded;
            subject = referent;
        }
        if !matches!(
            checker.typed.types.get(subject),
            Shape::Function { .. } | Shape::Item(..) | Shape::Closure(..)
        ) {
            return Ok(None);
        }
        if !capture_supports(checker, terms, subject.into(), kind) {
            return Ok(None);
        }
        let (signature, output) = Self::call_tuple_signature(checker, terms, tuple);
        let prior_mismatch = std::mem::take(&mut self.callable_lifetime_mismatch);
        let outcome = (|| {
            let outcome = self.prove_call_signature(
                checker,
                source,
                terms,
                (assumptions, true),
                subject.into(),
                signature,
            )?;
            if matches!(outcome, Outcome::Missing)
                && self.callable_lifetime_mismatch
                && let Some(applied) =
                    Self::complete_inferred_item_signature(checker, source, terms, subject)?
            {
                self.callable_lifetime_mismatch = false;
                return self.prove_call_signature(
                    checker,
                    source,
                    terms,
                    (assumptions, true),
                    applied,
                    signature,
                );
            }
            Ok(outcome)
        })();
        self.callable_lifetime_mismatch |= prior_mismatch;
        if !matches!(outcome?, Outcome::Proven(_)) {
            return Ok(None);
        }
        let output = terms
            .finish_known(&mut checker.typed.types, output)
            .map_err(|failure| checker.error(source, failure.message()))?;
        let types = &mut checker.typed.types;
        // The tuple equation inferred its output under a function binder.
        // The associated result belongs to the caller's frame.
        Ok(output.map(|output| {
            regions::substitute::Substituter::default().rewrite(
                types,
                output,
                0,
                &|region, nesting| match region {
                    Region::Bound { depth, index } if depth > nesting => Region::Bound {
                        depth: depth - 1,
                        index,
                    },
                    other => other,
                },
            )
        }))
    }

    pub(in crate::names::types) fn async_closure_result(
        &mut self,
        (checker, site, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        member: DefId,
        application: Application,
        regions: List,
    ) -> Result<Option<TypeId>> {
        use crate::names::source_bindings::Role;
        let Some(output) =
            self.project_call_output(checker, site, terms, assumptions, application)?
        else {
            return Ok(None);
        };
        if checker.graph.role(Role::AsyncFnOnceOutput) == Some(member) {
            return Ok(Some(output));
        }
        let types = &mut checker.typed.types;
        let Shape::Closure(id, ..) = types.get(application.subject) else {
            unreachable!()
        };
        let owner = store::OpaqueId {
            owner: id.symbol(),
            index: u32::from(checker.graph.role(Role::CallOnceFuture) == Some(member)),
        };
        let arguments = types
            .arguments
            .intern(&[output.into(), application.subject.into()]);
        Ok(Some(types.intern(Shape::Future(owner, regions, arguments))))
    }

    fn complete_inferred_item_signature(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        item: TypeId,
    ) -> Result<Option<Term>> {
        use super::super::generics::substitute::Substitute;

        let typed = &mut checker.typed;
        let Shape::Item(def, stored, arguments, lifetimes) = typed.types.get(item) else {
            return Ok(None);
        };
        if arguments == List::EMPTY {
            return Ok(None);
        }
        let (Some(template), Some(declaration)) =
            (typed.templates.get(&def), typed.definitions[def.index()])
        else {
            return Ok(None);
        };
        let Shape::Item(_, signature, ..) = typed.types.get(declaration) else {
            return Ok(None);
        };
        let (
            Shape::Function {
                binders: decl_binders,
                ..
            },
            Shape::Function { binders, .. },
        ) = (typed.types.get(signature), typed.types.get(stored))
        else {
            return Ok(None);
        };
        // Arguments inferred after opening a signature belong to the caller's
        // frame. Reapply them under the declaration's signature binder before
        // projecting the result.
        let arguments = typed.types.arguments.get(arguments).to_vec();
        let region_args = typed.types.region_lists.get(lifetimes).to_vec();
        if !region_args.is_empty()
            && decl_binders != 0
            && (binders != 0 || region_args.len() != decl_binders as usize)
        {
            return Ok(None);
        }
        let mut substitute = Substitute::new(
            &mut typed.types,
            terms,
            checker.graph,
            source,
            |parameter| template.argument(&typed.templates, &arguments, parameter),
        );
        let applied = if region_args.is_empty() || decl_binders == 0 {
            substitute.apply(signature)?
        } else {
            substitute.apply_signature(signature, 0, &region_args, false)?
        };
        Ok((applied != stored.into()).then_some(applied))
    }

    // A blanket impl can learn its inputs and associated result from
    // a callable whose own type arguments are still open. Read
    // only its public, unquantified signature. Matching the complete impl
    // still proves the callable kind and any additional conditions.
    pub(super) fn preview_open_callback(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        subject: Term,
        expected: Term,
    ) -> Result<bool> {
        let subject = terms.find_root(subject);
        let types = &checker.typed.types;
        if subject.concrete().is_some()
            || !matches!(
                terms.shape(types, terms.find_root(expected)),
                Some(Shape::Function { binders: 0, .. })
            )
        {
            return Ok(false);
        }
        let actual = match terms.shape(types, subject) {
            // A closure can expose the receiver of a forwarded item
            // while a shared numeric input is still open. Its signature
            // must be independent of the enclosing binder.
            Some(Shape::Closure(_, signature, ..) | Shape::Item(_, signature, ..))
                if matches!(
                    terms.shape(types, terms.find_root(signature)),
                    Some(Shape::Function { binders: 0, .. })
                ) && !terms
                    .has_free_bound_regions(types, signature)
                    .map_err(|failure| checker.error(source, failure.message()))? =>
            {
                signature
            }
            Some(Shape::Opaque(id, _, lifetimes, args)) => {
                let declaration = checker.typed.opaque_by_id(id);
                if declaration.parent.is_some() || declaration.trait_result {
                    return Ok(false);
                }
                let Some((signature, 0)) = checker.contextual_call_signature(
                    declaration.bounds.iter().map(|&(_, predicate)| predicate),
                    |ty| ty == declaration.application,
                ) else {
                    return Ok(false);
                };
                let source_bound =
                    matches!(signature, super::super::ContextualCallable::Source { .. });
                let lifetimes = declaration.region_arguments(types.region_lists.get(lifetimes));
                let mut rewrite = regions::substitute::Substituter::default();
                let mut signature =
                    signature.function_type(&mut checker.typed.types, 0, &mut rewrite);
                if checker.typed.types.contains_projection(signature) {
                    return Ok(false);
                }
                if checker.typed.types.has_regions(signature) {
                    if !source_bound || lifetimes.is_empty() {
                        return Ok(false);
                    }
                    // An unquantified source predicate names the producer's
                    // captured regions directly in its tuple and output.
                    let env = regions::substitute::Substitution {
                        arguments: &lifetimes,
                        captures: &[],
                        remove_binder: false,
                    };
                    signature = rewrite.signature(&mut checker.typed.types, signature, 0, &env);
                }
                let types = &checker.typed.types;
                let captures = terms.item_arguments(types, subject, args).to_vec();
                super::substitute_condition_type(
                    checker,
                    source,
                    terms,
                    signature,
                    (Some(id.owner), &[], &captures),
                    None,
                )?
            }
            _ => return Ok(false),
        };
        let checkpoint = terms.checkpoint();
        let relation = terms.relate(
            &checker.typed.types,
            actual,
            expected,
            Relation::CallableInference { inputs_only: false },
            true,
        );
        terms.resolve_checkpoint(checkpoint, relation.is_ok());
        match relation {
            Ok(()) => Ok(true),
            Err(Failure::Budget) => Err(checker.error(source, Failure::Budget.message())),
            Err(_) => Ok(false),
        }
    }

    pub(super) fn preview_call_output(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        subject: Term,
        inputs: Term,
    ) -> Result<Option<Term>> {
        let (subject, inputs) = (terms.root(subject), terms.root(inputs));
        let types = &checker.typed.types;
        if matches!(terms.shape(types, subject), Some(Shape::Opaque(..)))
            && matches!(terms.shape(types, inputs), Some(Shape::Tuple(_)))
            && subject.concrete().is_none()
        {
            let (required, output) = Self::call_tuple_signature(checker, terms, inputs);
            return Self::preview_open_callback(checker, source, terms, subject, required)
                .map(|matched| matched.then_some(output));
        }
        let signature = match terms.shape(types, subject) {
            Some(Shape::Closure(_, signature, ..) | Shape::Item(_, signature, ..)) => {
                terms.find_root(signature)
            }
            Some(Shape::Function { .. }) => subject,
            _ => return Ok(None),
        };
        let Some(Shape::Function {
            binders: 0, result, ..
        }) = terms.shape(types, signature)
        else {
            return Ok(None);
        };
        if !matches!(terms.shape(types, inputs), Some(Shape::Tuple(_)))
            || !capture_supports(checker, terms, subject, CallTrait::Once)
            || !has_previewable_result(types, terms, result)
            || terms
                .has_free_bound_regions(types, result)
                .map_err(|failure| checker.error(source, failure.message()))?
        {
            return Ok(None);
        }
        // The caller can use this result before its nested type arguments
        // are known. No free bound region crosses the function frame.
        let (required, output) = Self::call_tuple_signature(checker, terms, inputs);
        let proof = self.prove_call_signature(
            checker,
            source,
            terms,
            (assumptions, true),
            subject,
            required,
        )?;
        Ok(matches!(proof, Outcome::Proven(_)).then_some(output))
    }

    fn call_tuple_signature(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        tuple: Term,
    ) -> (Term, Term) {
        let types = &mut checker.typed.types;
        let Some(Shape::Tuple(elements)) = terms.shape(types, tuple) else {
            unreachable!()
        };
        let len = terms.list_len(types, tuple, elements);
        let mut inline = [Term::from(store::UNIT); 4];
        let wide;
        // The argument tuple is in the caller's frame. Its free regions
        // remain outside the synthetic function frame used by the relation.
        let mut regions = regions::substitute::Substituter::default();
        let children = (0..len).map(|index| {
            let child = terms.root(terms.list_child(types, tuple, elements, index));
            let Some(ty) = child.concrete() else {
                return child;
            };
            regions
                .rewrite(types, ty, 0, &|region, nesting| match region {
                    Region::Bound { depth, .. } if depth >= nesting => {
                        regions::substitute::shift(region, 1)
                    }
                    _ => region,
                })
                .into()
        });
        let inputs = if let Some(slots) = inline.get_mut(..len) {
            for (slot, child) in slots.iter_mut().zip(children) {
                *slot = child;
            }
            &*slots
        } else {
            wide = children.collect::<Vec<_>>();
            &wide
        };
        let result = terms.variable(Class::Any);
        let signature = terms.defer_structure(
            Shape::Function {
                binders: 0,
                parameters: List::EMPTY,
                result,
                unsafe_: false,
                abi: store::Abi::Rust,
                variadic: false,
            },
            inputs,
        );
        (signature, result)
    }

    fn prove_call_signature(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        (assumptions, tuple): (&Assumptions, bool),
        subject: Term,
        required: Term,
    ) -> Result<Outcome> {
        let types = &checker.typed.types;
        let subject_shape = terms.shape(types, subject);
        let signature = match subject_shape {
            Some(Shape::Item(_, signature, ..) | Shape::Closure(_, signature, ..)) => {
                terms.root(signature)
            }
            Some(Shape::Function { .. }) => subject,
            _ => return Ok(Outcome::Missing),
        };
        let Some(Shape::Function {
            unsafe_: false,
            abi: store::Abi::Rust,
            variadic: false,
            binders,
            ..
        }) = terms.shape(types, signature)
        else {
            return Ok(Outcome::Missing);
        };
        if signature == required {
            return Ok(Outcome::Proven(Evidence::Builtin));
        }
        // A late argument can carry the caller's lifetime. Reapply it
        // before opening a binder or inferring an output in the required
        // signature. Even a function without lifetime parameters has
        // a signature frame that the caller's borrow must cross.
        // A now-concrete result can still refer to the caller's lifetime
        // through an inferred type argument of the item.
        let signature = if (binders != 0
            || required.concrete().is_none_or(|ty| types.has_regions(ty)))
            && checker.for_lowir
            && let Some(Shape::Item(_, _, args, _)) = subject_shape
            && let Some(item) = subject.concrete()
            && types.arguments.get(args).iter().any(|&arg| match arg {
                Argument::Type(ty) => ty.concrete().is_some_and(|ty| types.has_regions(ty)),
                Argument::Const(_) => false,
            }) {
            Self::complete_inferred_item_signature(checker, source, terms, item)?
                .unwrap_or(signature)
        } else {
            signature
        };

        let required = if checker.for_lowir && assumptions.has_equations() {
            self.normalize_call_trait_io(
                checker,
                source,
                terms,
                assumptions,
                (required, CallIo::Assumed),
            )?
        } else {
            required
        };
        if checker.for_lowir
            && binders != 0
            && signature.concrete().is_none()
            && (matches!(subject_shape, Some(Shape::Item(..)))
                || checker.graph.has_source_sysroot()
                    && matches!(subject_shape, Some(Shape::Closure(..))))
            && matches!(
                terms.shape(&checker.typed.types, required),
                Some(Shape::Function { binders: 0, .. })
            )
        {
            return self.prove_inferred_callable_signature(
                checker,
                source,
                terms,
                (assumptions, tuple),
                subject,
                (signature, required),
            );
        }
        let types = &checker.typed.types;
        let type_checkpoint = types.checkpoint();
        let witness_base = self.next_witness;
        let (signature, captured) = if checker.for_lowir
            && matches!(subject_shape, Some(Shape::Closure(..)))
            && self.next_witness.is_some()
            && let Some(signature) = signature.concrete()
            && types.has_regions(signature)
        {
            self.open_captured_call_regions(checker, source, signature)?
        } else {
            (signature, Vec::new())
        };
        let original = signature;
        let signature = if binders != 0
            && matches!(
                terms.shape(&checker.typed.types, required),
                Some(Shape::Function { binders: 0, .. })
            ) {
            let Some(signature) = signature.concrete() else {
                return Ok(Outcome::Deferred);
            };
            let shape = self.open_call_trait_shape(checker, source, signature, binders)?;
            let types = &mut checker.typed.types;
            if tuple {
                let Shape::Function { parameters, .. } = shape else {
                    unreachable!()
                };
                let inputs: Vec<_> = types
                    .lists
                    .get(parameters)
                    .iter()
                    .map(|&ty| ty.into())
                    .collect();
                terms.defer_structure(
                    shape.map(std::convert::Into::into, |_| List::EMPTY),
                    &inputs,
                )
            } else {
                types.intern(shape).into()
            }
        } else {
            signature
        };
        // An item or closure still instantiates its extra input lifetimes
        // when selecting a concrete implementation for the call.
        let general_callable = !tuple
            && binders != 0
            && matches!(subject_shape, Some(Shape::Item(..) | Shape::Closure(..)))
            && matches!(terms.shape(&checker.typed.types, required),
                Some(Shape::Function { binders: needed, .. }) if binders > needed);
        let relation = if checker.for_lowir && (!self.selecting_instance || general_callable) {
            Relation::CallableProof
        } else {
            Relation::TraitEqual
        };
        let mut checkpoint = terms.checkpoint();
        // Applicability probes have no witness slots. A result inferred
        // here can become the input of a second projection. Preserve
        // the caller's borrow before comparing the erased signature.
        let infer =
            binders != 0 && witness_base.is_none() && !self.selecting_instance && checker.for_lowir;
        let compare = |types: &mut store::Types, terms: &mut Terms, actual, expected| {
            if infer
                && let Some(Shape::Function {
                    binders: 0, result, ..
                }) = terms.shape(types, expected)
                && terms.variable_class(terms.find_root(result)).is_some()
            {
                terms.infer_callback_result(types, original, expected)?;
            }
            terms.relate(types, actual, expected, relation, true)
        };
        let compared = compare(&mut checker.typed.types, terms, signature, required);
        let mut normalization = None;
        // Two spellings of one associated type can differ before
        // normalization: `<&'a mut T as It>::Item` in the requirement and the
        // closure's `<T as It>::Item`, selected through `impl It for &mut I`.
        // Like a projection against another type, both sides are normalized
        // and compared again.
        let projected = |term: Term| {
            terms
                .find_root(term)
                .concrete()
                .is_none_or(|ty| checker.typed.types.contains_projection(ty))
        };
        let normalize = match compared {
            Err(Failure::OpaqueProjection) => true,
            Err(Failure::Mismatch) => projected(signature) && projected(required),
            _ => false,
        };
        let result: Result<_> = if normalize {
            terms.resolve_checkpoint(checkpoint, false);
            checkpoint = terms.checkpoint();
            normalization = Some((
                checker.type_publication_revision(),
                self.requirements.len(),
                self.equalities.len(),
                self.alias_equalities,
                self.witness_mode,
            ));
            (|| {
                let expected = self.normalize_call_trait_io(
                    checker,
                    source,
                    terms,
                    assumptions,
                    (required, CallIo::Selected),
                )?;
                let actual = self.normalize_call_trait_io(
                    checker,
                    source,
                    terms,
                    assumptions,
                    (signature, CallIo::Selected),
                )?;
                Ok(if expected != required || actual != signature {
                    compare(&mut checker.typed.types, terms, actual, expected)
                } else {
                    compared
                })
            })()
        } else {
            Ok(compared)
        };
        let proven = matches!(result, Ok(Ok(())));
        terms.resolve_checkpoint(checkpoint, proven);
        if !proven {
            self.next_witness = witness_base;
            let mut rewind = true;
            if let Some((revision, requirements, equalities, aliases, mode)) = normalization {
                self.requirements.truncate(requirements);
                self.equalities.truncate(equalities);
                self.alias_equalities = aliases;
                self.witness_mode = mode;
                rewind = revision == checker.type_publication_revision();
            }
            if rewind {
                checker.typed.types.rewind(type_checkpoint);
            }
        }
        match result? {
            Ok(()) => {
                self.equalities.extend(captured);
                self.equalities.extend(terms.region_pairs.iter().copied());
                Ok(Outcome::Proven(Evidence::Builtin))
            }
            Err(Failure::Budget) => Err(checker.error(source, Failure::Budget.message())),
            Err(Failure::Unresolved) => Ok(Outcome::Deferred),
            Err(Failure::CallableLifetimeIdentity) => {
                self.callable_lifetime_mismatch = true;
                Ok(Outcome::Missing)
            }
            Err(_) => Ok(Outcome::Missing),
        }
    }

    fn prove_inferred_callable_signature(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        (assumptions, tuple): (&Assumptions, bool),
        subject: Term,
        (signature, required): (Term, Term),
    ) -> Result<Outcome> {
        // Settle the callable's type arguments before opening its late-bound
        // signature. Only the ordinary proof can commit those equations.
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let result = (|| {
            // A tuple obligation supplies only input types. Its synthetic
            // result hole cannot capture a still-closed signature binder.
            match terms.relate(
                &checker.typed.types,
                signature,
                required,
                Relation::CallableInference { inputs_only: tuple },
                true,
            ) {
                Ok(()) => {}
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(_) => return Ok(Outcome::Deferred),
            }
            let complete = terms
                .finish_known(&mut checker.typed.types, signature)
                .map_err(|failure| checker.error(source, failure.message()))?;
            if complete.is_none() {
                return Ok(Outcome::Deferred);
            }
            self.prove_call_signature(
                checker,
                source,
                terms,
                (assumptions, tuple),
                subject,
                required,
            )
        })();
        let proven = matches!(result, Ok(Outcome::Proven(_)));
        terms.resolve_checkpoint(checkpoint, proven);
        if !proven && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        result
    }

    fn open_captured_call_regions(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        signature: TypeId,
    ) -> Result<(Term, Vec<(Region, Region)>)> {
        let mut walk = regions::types::Walk::default();
        let free = &walk.summary(&checker.typed, signature).free;
        let mut captured = Vec::new();
        for &region in free {
            if matches!(region, Region::Bound { depth: 0, .. }) {
                captured.push((region, self.witness_region(checker, source)?));
            }
        }
        if captured.is_empty() {
            return Ok((signature.into(), captured));
        }
        // A result type hole can bind under the call signature and later
        // be read outside it. Use caller witnesses for the captured slots.
        let many =
            (captured.len() > 4).then(|| captured.iter().copied().collect::<HashMap<_, _>>());
        let rewrite = self.projection_regions.get_or_insert_with(Box::default);
        rewrite.reset();
        let types = &mut checker.typed.types;
        let mapped = rewrite.rewrite(types, signature, 0, &|region, nesting| {
            if let Region::Bound { depth, index } = region
                && depth == nesting
            {
                let origin = Region::Bound { depth: 0, index };
                let witness = if let Some(many) = &many {
                    many.get(&origin).copied()
                } else {
                    captured
                        .iter()
                        .find_map(|&(slot, witness)| (slot == origin).then_some(witness))
                };
                witness.unwrap_or(region)
            } else {
                region
            }
        });
        Ok((mapped.into(), captured))
    }

    /// rustc normalizes an obligation before matching it against a premise.
    /// A callable goal can still spell an input as `<&'a mut T as It>::Item`
    /// after its receiver was inferred, while the premise holds the normal
    /// form `<T as It>::Item` selected through `impl It for &mut I`.
    pub(super) fn match_normalized_callable_goal(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        (assumptions, goal, premise): (&Assumptions, &Goal, Application),
        matched: std::result::Result<HeaderMatch, Failure>,
    ) -> Result<std::result::Result<HeaderMatch, Failure>> {
        let callable = checker.graph.call_trait(goal.definition).is_some()
            || assumptions.source_body && checker.graph.source_call_kind(goal.definition).is_some();
        let [Argument::Type(input)] = goal.arguments[..] else {
            return Ok(matched);
        };
        if !callable || !matches!(matched, Err(Failure::Mismatch | Failure::OpaqueProjection)) {
            return Ok(matched);
        }
        let input = terms.root(input);
        let checkpoint = terms.checkpoint();
        let saved = (
            self.requirements.len(),
            self.equalities.len(),
            self.alias_equalities,
            self.witness_mode,
            self.next_witness,
        );
        // A signature's inputs are under its own binder; an argument tuple
        // is an ordinary trait input.
        let normalized = if matches!(
            terms.shape(&checker.typed.types, input),
            Some(Shape::Function { .. })
        ) {
            self.normalize_call_trait_io(
                checker,
                source,
                terms,
                assumptions,
                (input, CallIo::Selected),
            )?
        } else if let Some(resolved) = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?
            .filter(|resolved| resolved.contains_projection(&checker.typed.types))
        {
            let normalized = self.normalize_application(checker, source, assumptions, resolved)?;
            match checker.typed.types.arguments.get(normalized.arguments) {
                &[Argument::Type(ty)] if normalized != resolved => ty,
                _ => input,
            }
        } else {
            input
        };
        let retried = if normalized == input {
            Ok(matched)
        } else {
            let normalized_goal = Goal {
                arguments: vec![Argument::Type(normalized)],
                ..goal.clone()
            };
            self.match_header(
                (checker, source, terms),
                &normalized_goal,
                premise,
                super::HeaderInputs::default(),
                None,
                None,
            )
        };
        let retained = matches!(retried, Ok(Ok(_)));
        terms.resolve_checkpoint(checkpoint, retained);
        if !retained {
            let (requirements, equalities, aliases, mode, witness) = saved;
            self.requirements.truncate(requirements);
            self.equalities.truncate(equalities);
            self.alias_equalities = aliases;
            self.witness_mode = mode;
            self.next_witness = witness;
        }
        retried
    }

    fn normalize_call_trait_io(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (signature, mode): (Term, CallIo),
    ) -> Result<Term> {
        let types = &checker.typed.types;
        if signature
            .concrete()
            .is_some_and(|ty| !types.contains_projection(ty))
        {
            return Ok(signature);
        }
        let Some(Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        }) = terms.shape(types, signature)
        else {
            return Ok(signature);
        };
        let len = terms.list_len(types, signature, parameters);
        let children = (0..len).map(|index| terms.list_child(types, signature, parameters, index));
        let mut inline = [Term::from(store::UNIT); 4];
        let mut wide;
        let inputs = if let Some(slots) = inline.get_mut(..len) {
            for (slot, child) in slots.iter_mut().zip(children) {
                *slot = child;
            }
            slots
        } else {
            wide = children.collect::<Vec<_>>();
            &mut wide
        };
        let mut output = result;
        let mut changed = false;
        // Each known input can be selected independently of inference in the
        // other inputs and result. Leave those variables in the caller's terms.
        // Inputs and result are under the signature's binder. Its slots are
        // not caller regions, and caller results are rebased past it.
        for slot in inputs.iter_mut().chain(std::iter::once(&mut output)) {
            let Some(known) = terms
                .finish_known(&mut checker.typed.types, *slot)
                .map_err(|failure| checker.error(source, failure.message()))?
            else {
                continue;
            };
            if checker.typed.types.contains_projection(known) {
                let normalized = match mode {
                    CallIo::Assumed => {
                        // A written input equation can determine which type
                        // is propagated through the callback to its output.
                        let mut roots = [known];
                        let nesting = self.premise_binders + 1;
                        assumptions.normalize_equations(checker, source, &mut roots, nesting)?;
                        roots[0]
                    }
                    CallIo::Selected => self.under_binders(1, |proof| {
                        proof.normalize_constraint_type(checker, source, assumptions, known)
                    })?,
                };
                if normalized != known {
                    *slot = normalized.into();
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(signature);
        }
        Ok(terms.structure(
            &mut checker.typed.types,
            Shape::Function {
                binders,
                parameters: List::EMPTY,
                result: output,
                unsafe_,
                abi,
                variadic,
            },
            inputs,
        ))
    }

    fn open_call_trait_signature(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        signature: TypeId,
        binders: u32,
    ) -> Result<Term> {
        let shape = self.open_call_trait_shape(checker, source, signature, binders)?;
        Ok(checker.typed.types.intern(shape).into())
    }

    fn open_call_trait_shape(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        signature: TypeId,
        binders: u32,
    ) -> Result<Shape<TypeId>> {
        let mut arguments = Vec::with_capacity(binders as usize);
        for _ in 0..binders {
            let region = if self.next_witness.is_some() {
                self.witness_region(checker, source)?
            } else {
                // Applicability probes replay the selected candidate with
                // witnesses. Concrete instance selection already erased regions.
                Region::Erased
            };
            arguments.push(region);
        }
        let env = regions::substitute::Substitution {
            arguments: &arguments,
            captures: &[],
            remove_binder: false,
        };
        let types = &mut checker.typed.types;
        Ok(
            regions::substitute::Substituter::default().map_signature_shape(
                types,
                types.get(signature),
                0,
                &|region, depth| env.region(region, depth),
                regions::substitute::SignatureOrder::Inputs,
            ),
        )
    }
}

pub(super) fn open_copy_clone(
    checker: &Checker<'_>,
    terms: &Terms,
    goal: &Goal,
) -> Option<Outcome> {
    use crate::names::source_bindings::Role;

    if !goal.arguments.is_empty()
        || goal.lifetimes != List::EMPTY
        || ![Role::Copy, Role::Clone]
            .into_iter()
            .any(|role| checker.graph.role(role) == Some(goal.definition))
    {
        return None;
    }
    match terms.shape(&checker.typed.types, terms.find_root(goal.subject))? {
        Shape::Item(..) | Shape::Function { .. } => Some(Outcome::Proven(Evidence::Builtin)),
        // A provisional signature does not refute Clone. Wait until the
        // capture product can supply a complete proof for the selected call.
        Shape::Closure(..) => Some(Outcome::Deferred),
        _ => None,
    }
}

pub(super) fn proves_closure_destruct(checker: &Checker<'_>, terms: &Terms, goal: &Goal) -> bool {
    let types = &checker.typed.types;
    // Ordinary destruction depends on the captures before the signature is known.
    if !goal.assumption_only
        && checker.graph.has_source_sysroot()
        && checker
            .constant_language
            .as_ref()
            .and_then(|language| language.destruct)
            == Some(goal.definition)
        && goal.arguments.is_empty()
        && goal.lifetimes == List::EMPTY
        && let Some(Shape::Closure(_, _, _, environment)) =
            terms.shape(types, terms.find_root(goal.subject))
    {
        terms
            .find_root(environment)
            .concrete()
            .is_some_and(|ty| types.well_formed(ty))
    } else {
        false
    }
}

pub(super) fn capture_supports(
    checker: &Checker<'_>,
    terms: &Terms,
    subject: Term,
    required: CallTrait,
) -> bool {
    capture_support(checker, terms, subject, required) == Some(true)
}

fn capture_support(
    checker: &Checker<'_>,
    terms: &Terms,
    subject: Term,
    required: CallTrait,
) -> Option<bool> {
    match terms.shape(&checker.typed.types, subject) {
        // Every closure can be consumed. Stronger callable bounds require
        // the selected capture access, not an optimistic default kind.
        Some(Shape::Closure(..)) if required == CallTrait::Once => Some(true),
        Some(Shape::Closure(id, ..)) => checker
            .typed
            .known_closure_kind(id)
            .map(|kind| kind <= required),
        Some(Shape::Item(def, ..)) => Some(checker.typed.target_features(def).is_empty()),
        _ => Some(true),
    }
}
