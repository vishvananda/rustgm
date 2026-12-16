use super::{
    Argument, Body, Clause, DefId, Goal, Missing, NonZeroU32, Predicate, Region, RegionFact,
    RegionOrigin, Result, Shape, Site, Substitute, Term, TypeId, store,
};
use crate::names::types::FactResult;
use crate::names::types::body::methods::SelectedReceiver;
use store::List;

const RECEIVER_LIFETIME: Region = Region::Bound { depth: 0, index: 0 };

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn opaque_family_receiver(
        &self,
        base: TypeId,
        method: DefId,
    ) -> bool {
        self.scratch
            .trait_work
            .assumptions
            .has_quantified_equations()
            && matches!(self.checker.typed.types.get(base), Shape::Opaque(..))
            && self.checker.borrowed_family_result(method).is_some()
    }

    pub(in crate::names::types::body) fn specialize_opaque_family_receiver(
        &mut self,
        source: Site,
        method: DefId,
        item: Term,
        arguments: &[Argument],
        goal: &Goal,
        (receiver, slots): (&mut SelectedReceiver, NonZeroU32),
    ) -> Result<Option<Term>> {
        let [Argument::Type(subject)] = arguments else {
            return Ok(None);
        };
        let Some(subject) = subject.concrete() else {
            return Ok(None);
        };
        let Some((projected, 1)) = self.checker.borrowed_family_result(method) else {
            return Ok(None);
        };
        let Some(Shape::Item(_, signature, _, List::EMPTY)) = self.shape(item).1 else {
            return Ok(None);
        };
        let Some(template) = signature.concrete() else {
            return Ok(None);
        };
        let types = &self.checker.typed.types;
        let Shape::Projection(member, _, List::EMPTY, inputs) = types.get(projected) else {
            return Ok(None);
        };
        let Some(family) = self.checker.family(member) else {
            return Ok(None);
        };
        let formal = self.checker.typed.traits.identities[&goal.definition].subject;
        let (family_regions, family_arguments) = types.arguments.family_arguments(inputs);
        let occurrences = types.region_lists.get(family_regions).len();
        if !goal.arguments.is_empty()
            || goal.lifetimes != List::EMPTY
            || family_regions == List::EMPTY
            || types
                .region_lists
                .get(family_regions)
                .iter()
                .any(|&region| region != RECEIVER_LIFETIME)
            || family_arguments != List::EMPTY
            || !family.predicates.iter().all(|&(_, predicate)| {
                matches!(predicate, Predicate::Type(ty, Region::Bound { depth: 0, index })
                    if ty == formal && index < family.regions)
            })
        {
            return Ok(None);
        }
        let needs_outlives = !family.predicates.is_empty();
        let Shape::Function {
            binders: 1,
            parameters,
            ..
        } = types.get(template)
        else {
            return Ok(None);
        };
        if !types.lists.get(parameters).first().is_some_and(|&receiver| {
            matches!(types.get(receiver), Shape::Reference(_, RECEIVER_LIFETIME, ty) if ty == formal)
        }) {
            return Ok(None);
        }
        let (_, formal) = self.checker.typed.traits.method_traits[&method];
        let types = &mut self.checker.typed.types;
        let checkpoint = types.checkpoint();
        let revision = types.publication_revision;
        let projection = types.intern(Shape::Projection(member, subject, List::EMPTY, inputs));
        let work = &mut self.scratch.trait_work;
        let results = work.projected_results.get_or_insert_with(Box::default);
        let mut equation = results.dispatch_equation.take().unwrap_or_default();
        let result =
            work.assumptions
                .dispatch_equation(self.checker, source, projection, &mut equation)?;
        let selected = equation.selected().and_then(|(clause, bindings)| {
            (bindings == [Some(RECEIVER_LIFETIME)]).then_some(clause)
        });
        results.dispatch_equation = Some(equation);
        let Some((result, clause)) = result.zip(selected).filter(|&(result, clause)| {
            slots.get() == clause.regions && !self.checker.typed.types.contains_projection(result)
        }) else {
            let types = &mut self.checker.typed.types;
            if types.publication_revision == revision {
                types.rewind(checkpoint);
            }
            return Ok(None);
        };

        let first = self.regions.next;
        self.reserve_associated_receiver(source, receiver, 1)?;
        let invocation = Region::Pending(first);
        let selected = self.open_opaque_family_dispatch(source, clause, invocation, occurrences)?;
        if needs_outlives {
            self.require_predicate(source, Predicate::Type(subject, invocation));
        }
        let types = &mut self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let graph = self.checker.graph;
        let argument = |parameter| (parameter == formal).then_some(Argument::Type(subject.into()));
        let written = Substitute::new(types, terms, graph, source, argument)
            .with_callable_result(Some(result.into()))
            .defer_references()
            .apply_callable(template, true, &mut self.scratch.call_substitution)?;
        let opened = Substitute::new(types, terms, graph, source, argument)
            .with_callable_result(Some(selected.into()))
            .open_call(
                template,
                &[invocation],
                (true, true),
                &mut self.scratch.call_substitution,
            )?;
        Self::mark_family_invocation(receiver, opened);
        self.scratch
            .trait_work
            .projected_results
            .as_mut()
            .ok_or(Missing("projected results"))?
            .family_trait_slots
            .push((source, slots));
        Ok(Some(self.record_specialized_associated_item(
            source,
            method,
            (written, template),
            List::EMPTY,
            arguments,
        )))
    }

    fn open_opaque_family_dispatch(
        &mut self,
        source: Site,
        clause: Clause,
        invocation: Region,
        occurrences: usize,
    ) -> FactResult<TypeId> {
        let start = self
            .dispatch_proof_position()?
            .ok_or(Missing("dispatch proof position"))?;
        let bound = self.region_var(source, RegionOrigin::QuantifiedUniversal(1));
        self.open_family_trait_slots(source, clause.regions, RegionOrigin::QuantifiedProof);
        let compared = self.region_var(source, RegionOrigin::QuantifiedProof);
        self.publish_family_equality(source, bound, RECEIVER_LIFETIME);
        for _ in 0..occurrences {
            self.publish_family_equality(source, bound, compared);
        }
        clause.open(
            &mut self.checker.typed.types,
            &mut self.scratch.substitutions,
            &[compared],
        );
        let proof = self.checker.typed.contracts.dispatch_proofs.len();
        self.retain_dispatch_proof(source, Some(start))?;
        self.checker
            .typed
            .contracts
            .scoped_proofs
            .get_or_insert_with(Box::default)
            .push_explicit_binder(proof, 1)?;

        self.open_family_trait_slots(source, clause.regions, RegionOrigin::Inference);
        let witness = self.region_var(source, RegionOrigin::Inference);
        // Opening the callable result gives its comparison a fresh slot.
        // With this equality the witness already supplies the caller's
        // result, so the comparison slot has no independent equality.
        self.region_var(source, RegionOrigin::Inference);
        self.publish_family_equality(source, invocation, invocation);
        for _ in 0..occurrences {
            self.publish_family_equality(source, invocation, witness);
        }
        let types = &mut self.checker.typed.types;
        let Predicate::ProjectionEq(left, right) = clause.predicate else {
            unreachable!()
        };
        let mut projection = clause;
        projection.predicate = Predicate::WellFormed(left);
        projection.open(types, &mut self.scratch.substitutions, &[invocation]);
        clause.open(types, &mut self.scratch.substitutions, &[witness]);
        Ok(self
            .scratch
            .substitutions
            .nominal(types, right, &[invocation]))
    }

    fn publish_family_equality(&mut self, site: Site, left: Region, right: Region) {
        self.checker
            .typed
            .regions
            .push(RegionFact::equality(self.regions.root, site, left, right));
    }

    fn open_family_trait_slots(&mut self, source: Site, slots: u32, origin: RegionOrigin) {
        for _ in 0..slots {
            self.region_var(source, origin);
        }
    }

    pub(in crate::names::types::body) fn finish_family_trait_invocations(&mut self) {
        let Some(work) = &mut self.scratch.trait_work.projected_results else {
            return;
        };
        for (source, slots) in work.family_trait_slots.drain(..) {
            // The invocation instantiates the selected trait premise as
            // well as its separately quantified family equality. Its
            // unused trait slots have no constraints in the caller.
            for _ in 0..slots.get() {
                self.regions.fresh(
                    &mut self.checker.typed.regions,
                    source,
                    RegionOrigin::Inference,
                );
            }
        }
    }
}
