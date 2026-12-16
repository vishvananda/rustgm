use super::super::selection::Head;
use super::{
    Annotation, Application, Checker, DefId, Implementation, List, NonZeroU32, Region, Shape,
    TypeId, Types,
};
use crate::names::types::FactResult;
use crate::names::types::regions::substitute::{Substituter, Substitution};
use crate::source::Missing;

#[derive(Clone, Copy)]
pub(super) struct CapturedReceiver {
    pub(super) implementation: Implementation,
    pub(super) result: TypeId,
}

impl CapturedReceiver {
    pub(super) fn of(
        checker: &Checker<'_>,
        implementation: Implementation,
        member: DefId,
    ) -> Option<Self> {
        let types = &checker.typed.types;
        let subject = implementation.application.subject;
        if implementation.universals == 0
            || checker.parameterized(implementation.owner)
            || implementation.application.arguments != List::EMPTY
            || !matches!(types.get(subject), Shape::Aggregate(_, _, _, arguments) if arguments != List::EMPTY)
            || !types.has_regions(subject)
            || types.has_parameters(subject)
            || types.contains_projection(subject)
        {
            return None;
        }
        let definition = checker
            .typed
            .traits
            .results
            .as_ref()?
            .find_definition(implementation.owner, member)?;
        let result = checker.typed.definitions[definition.index()]?;
        matches!(types.get(result), Shape::Reference(_, Region::Bound { depth: 0, index }, referent)
            if index < implementation.universals && !types.has_regions(referent) && !types.has_parameters(referent)
                && !types.contains_projection(referent))
            .then_some(Self { implementation, result })
    }

    pub(super) fn captures(types: &Types, lifetimes: List, depth: u32, caller: u32) -> bool {
        let lifetimes = types.region_lists.get(lifetimes);
        depth != 0 && !lifetimes.is_empty() && lifetimes.iter().all(|region| {
            matches!(*region, Region::Bound { depth: owner, index } if owner == depth && index < caller)
        })
    }

    pub(super) fn retain_subject(
        self,
        types: &mut Types,
        substitution: &mut Substituter,
        lifetimes: &[Region],
    ) {
        let env = Substitution {
            arguments: lifetimes,
            captures: &[],
            remove_binder: false,
        };
        substitution.reset();
        substitution.apply(types, self.implementation.application.subject, 0, &env);
    }
}

impl Annotation<'_, '_> {
    pub(super) fn retain_captured_alias_receiver(
        &mut self,
        member: DefId,
        goal: Application,
        depth: u32,
    ) -> FactResult<()> {
        if !self.checker.inspect_traits || self.checker.header_readiness.is_some() {
            return Ok(());
        }
        let Some(caller) = self.frames.first().map(|frame| frame.next) else {
            return Ok(());
        };
        let typed = &mut self.checker.typed;
        let Shape::Aggregate(def, ..) = typed.types.get(goal.subject) else {
            return Ok(());
        };
        if !typed.types.has_parameters(goal.subject)
            || goal.arguments != List::EMPTY
            || !CapturedReceiver::captures(&typed.types, goal.lifetimes, depth, caller)
            || !typed
                .traits
                .candidates_for((goal.definition, Head::Parameter), false)
                .is_empty()
        {
            return Ok(());
        }
        let &[index] = typed
            .traits
            .candidates_for((goal.definition, Head::Nominal(def)), false)
        else {
            return Ok(());
        };
        let implementation = typed.traits.implementations[index as usize];
        let Some(receiver) = CapturedReceiver::of(self.checker, implementation, member) else {
            return Ok(());
        };
        // This is a declaration schema. Its quantified receiver starts
        // after the written outer aliases and grants no parent proof.
        let first = NonZeroU32::MIN
            .checked_add(caller)
            .ok_or(Missing("alias receiver base"))?;
        let end = first
            .checked_add(implementation.universals)
            .ok_or(Missing("alias receiver range"))?;
        let lifetimes: Vec<_> = Region::pending_between(first, end).collect();
        receiver.retain_subject(
            &mut self.checker.typed.types,
            &mut self.substitutions,
            &lifetimes,
        );
        Ok(())
    }
}
