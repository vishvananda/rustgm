use super::{
    Application, Argument, Assumptions, Checker, Evidence, Goal, List, Outcome, Result, Site,
    Terms, TraitProof,
};
use crate::names::source_bindings::Role;

impl Checker<'_> {
    pub(in crate::names::types) fn source_product_trait_fields(
        &self,
        goal: Application,
    ) -> Option<List> {
        if goal.arguments != List::EMPTY
            || goal.lifetimes != List::EMPTY
            || ![Role::Copy, Role::Clone]
                .into_iter()
                .any(|role| self.graph.role(role) == Some(goal.definition))
            || !self.typed.types.well_formed(goal.subject)
        {
            return None;
        }
        self.typed
            .types
            .tuple_storage(goal.subject)
            .map(|(_, fields)| fields)
    }
}

impl TraitProof {
    pub(super) fn prove_tuple_elements(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (goal, elements): (Application, List),
    ) -> Result<Outcome> {
        let count = checker.typed.types.lists.get(elements).len();
        let owns_scope = count > 1 && self.begin_subgoals(checker, source, assumptions, false);
        let checkpoint = terms.checkpoint();
        let requirements = self.requirements.len();
        let equalities = self.equalities.len();
        let witness = (self.next_witness, self.witness_mode);
        let condition_mark = self.checkpoint_conditions();
        let result = (|| {
            let mut deferred = false;
            let mut proven_field = None;
            for index in 0..count {
                let types = &checker.typed.types;
                let fields = types.lists.get(elements);
                let subject = fields[index];
                if proven_field == Some(subject) {
                    continue;
                }
                let repeated = fields.get(index + 1) == Some(&subject)
                    && !types.has_regions(subject)
                    && !types.contains_projection(subject);
                let effects = (
                    self.equalities.len(),
                    self.next_witness,
                    self.witness_mode,
                    self.cycle_hits,
                );
                checker.spend_trait_work(source)?;
                let mut premise =
                    Goal::from_application(&checker.typed.types, Application { subject, ..goal });
                // Derived PartialEq compares each field with its own type.
                if let [rhs] = premise.arguments.as_mut_slice() {
                    *rhs = Argument::Type(subject.into());
                }
                let Some(proven) =
                    self.check_premise(checker, source, terms, assumptions, &premise)?
                else {
                    return Ok(Outcome::Missing);
                };
                deferred |= !proven;
                // Identical rigid fields share this proof and its retained debts
                // within the tuple transaction. Each field still has its own call.
                proven_field = (repeated
                    && proven
                    && effects
                        == (
                            self.equalities.len(),
                            self.next_witness,
                            self.witness_mode,
                            self.cycle_hits,
                        ))
                    .then_some(subject);
            }
            if deferred {
                Ok(Outcome::Deferred)
            } else {
                Ok(Outcome::Proven(Evidence::Builtin))
            }
        })();
        let proven = matches!(result, Ok(Outcome::Proven(_)));
        terms.resolve_checkpoint(checkpoint, proven);
        self.finish_condition_candidate(condition_mark, proven)?;
        if !proven {
            self.requirements.truncate(requirements);
            self.equalities.truncate(equalities);
            self.restore_witnesses(witness.0);
            self.witness_mode = witness.1;
        }
        if owns_scope {
            self.end_subgoals(checker)?;
        }
        result
    }
}
