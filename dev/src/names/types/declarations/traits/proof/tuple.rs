use super::{
    Application, Argument, Assumptions, Checker, Evidence, Goal, List, Outcome, Result, Shape,
    Site, Term, Terms, TraitProof,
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

    /// The fields of a tuple that still holds inference variables, when
    /// `goal` asks for its builtin Copy or Clone.
    fn open_product_trait_fields(&self, terms: &Terms, goal: &Goal, root: Term) -> Option<List> {
        let clone = self
            .graph
            .clone_hook
            .as_ref()
            .map(|header| header.definition);
        let builtin = [Role::Copy, Role::Clone]
            .into_iter()
            .any(|role| self.graph.role(role) == Some(goal.definition))
            || clone == Some(goal.definition);
        if !builtin || !goal.arguments.is_empty() || goal.lifetimes != List::EMPTY {
            return None;
        }
        match terms.shape(&self.typed.types, root)? {
            Shape::Tuple(fields) => Some(fields),
            _ => None,
        }
    }
}

impl TraitProof {
    /// A tuple has builtin Copy and Clone when each element has them. An
    /// open tuple, such as a pair of integer literals in a receiver that a
    /// method lookup probes, proves its elements the same way.
    pub(super) fn prove_product_fields(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (goal, key, root): (&Goal, Option<Application>, Term),
    ) -> Result<Option<Outcome>> {
        let (premise, owner, fields) = if let Some(key) = key {
            let Some(fields) = checker.source_product_trait_fields(key) else {
                return Ok(None);
            };
            let premise = Goal::from_application(&checker.typed.types, key);
            (premise, key.subject.into(), fields)
        } else {
            let Some(fields) = checker.open_product_trait_fields(terms, goal, root) else {
                return Ok(None);
            };
            let premise = Goal {
                definition: goal.definition,
                assumption_only: false,
                origin: None,
                subject: root,
                lifetimes: goal.lifetimes,
                arguments: Vec::new(),
            };
            (premise, root, fields)
        };
        self.prove_tuple_elements(
            checker,
            source,
            terms,
            assumptions,
            (&premise, owner, fields),
        )
        .map(Some)
    }

    /// Prove `goal` for each element of `elements`, a list owned by `owner`.
    pub(super) fn prove_tuple_elements(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (goal, owner, elements): (&Goal, Term, List),
    ) -> Result<Outcome> {
        let count = terms.list_len(&checker.typed.types, owner, elements);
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
                let subject = terms.list_child(types, owner, elements, index);
                if proven_field == Some(subject) {
                    continue;
                }
                let repeated = index + 1 < count
                    && terms.list_child(types, owner, elements, index + 1) == subject
                    && subject
                        .concrete()
                        .is_some_and(|ty| !types.has_regions(ty) && !types.contains_projection(ty));
                let effects = (
                    self.equalities.len(),
                    self.next_witness,
                    self.witness_mode,
                    self.cycle_hits,
                );
                checker.spend_trait_work(source)?;
                let mut premise = Goal {
                    subject,
                    ..goal.clone()
                };
                // Derived PartialEq compares each field with its own type.
                if let [rhs] = premise.arguments.as_mut_slice() {
                    *rhs = Argument::Type(subject);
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
