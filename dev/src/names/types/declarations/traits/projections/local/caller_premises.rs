use super::super::super::proof::compatible_arguments;
use super::{
    Assumptions, Checker, DefId, Goal, HeaderScope, LocalProjections, ProjectionScope, Result,
    Shape, Site, Syntax, Terms,
};

impl LocalProjections {
    // A sole visible implementation cannot fix an unknown receiver until
    // the invocation's operands have had a chance to supply its type.
    pub(super) fn awaits_call_operands(
        checker: &Checker<'_>,
        terms: &Terms,
        (site, declaration, nesting): (Site, DefId, u32),
        goal: &Goal,
        scope: &HeaderScope<'_>,
    ) -> bool {
        if !checker.for_lowir {
            return false;
        }
        nesting == 0
            && terms.find_root(goal.subject).concrete().is_none()
            && Self::has_opaque_result_equation(checker, terms, goal, declaration)
            && (scope.publish.is_some()
                || checker
                    .public_opaque_result(terms, goal.subject, declaration, &goal.arguments, |_| {
                        None
                    })
                    .is_some())
            || scope.publish.is_some()
                && matches!(scope.kind, ProjectionScope::Opened)
                && matches!(
                    checker.syntax(site),
                    Syntax::Call(..) | Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
                )
                && terms
                    .shape(&checker.typed.types, terms.find_root(goal.subject))
                    .is_none()
    }

    /// A projected method result may name an applied nominal receiver
    /// before the arguments of the call have fixed its type parameters.
    /// Give a matching caller premise the same priority it has once
    /// the receiver has been interned.
    pub(super) fn awaits_caller_receiver(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        site: Site,
        goal: &Goal,
        assumptions: Option<&Assumptions>,
    ) -> Result<bool> {
        if !checker.for_lowir || checker.inspect_traits || !checker.graph.has_source_sysroot() {
            return Ok(false);
        }
        let subject = terms.find_root(goal.subject);
        let types = &checker.typed.types;
        if subject.concrete().is_none()
            && let Some(Shape::Aggregate(nominal, ..)) = terms.shape(types, subject)
            && let Some(assumptions) = assumptions
            && assumptions.matching(goal.definition).iter().any(|premise| {
                matches!(types.get(premise.subject), Shape::Aggregate(owner, ..) if owner == nominal)
                    && compatible_arguments(types, terms, premise.arguments, None, &goal.arguments)
            })
        {
            return Ok(terms.finish_known(&mut checker.typed.types, subject)
                .map_err(|failure| checker.error(site, failure.message()))?.is_none());
        }
        Ok(false)
    }

    /// rustc prefers a caller's where-clause to every implementation. While
    /// a premise for the goal's trait on its known subject can still match
    /// the open trait arguments, the operands must meet it: no header may
    /// commit its own arguments, and a later retry may not fall back to one.
    /// Records that the request waits for such a premise.
    pub(super) fn await_caller_premise(
        &mut self,
        checker: &Checker<'_>,
        terms: &mut Terms,
        assumptions: Option<&Assumptions>,
        (site, goal): (Site, &Goal),
    ) -> bool {
        let (Some(assumptions), Some(subject)) = (assumptions, terms.root(goal.subject).concrete())
        else {
            return false;
        };
        let types = &checker.typed.types;
        let premises = assumptions.subject_premises(checker, subject, goal.definition);
        let waits = premises.iter().any(|premise| {
            premise.definition == goal.definition
                && compatible_arguments(types, terms, premise.arguments, None, &goal.arguments)
        });
        if waits {
            self.awaited_premises
                .get_or_insert_with(Box::default)
                .insert((site, goal.definition));
        }
        waits
    }

    /// Whether the request at this site waited for a caller premise.
    pub(super) fn awaited_caller_premise(&self, site: Site, definition: DefId) -> bool {
        self.awaited_premises
            .as_ref()
            .is_some_and(|awaited| awaited.contains(&(site, definition)))
    }
}
