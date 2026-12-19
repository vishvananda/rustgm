use super::super::super::proof::compatible_arguments;
use super::{Assumptions, Checker, DefId, Goal, LocalProjections, Site, Terms};

impl LocalProjections {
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
