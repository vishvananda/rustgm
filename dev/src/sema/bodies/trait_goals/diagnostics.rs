//! Failed obligations preserve their typed source identity while choosing text.
use super::{Caller, Checker, Error, NodeId, Selection, Source, selection};
use crate::types::{infer::predicates::Predicate as Goal, parameters::predicates::Predicate};
use crate::{lex::token::Punctuation, sema::compiler_items::string_role, syntax::ast::Kind};

enum GoalDiagnostic {
    Authored,
    ConstImplementation,
    StringConcatenation,
}

impl Checker<'_> {
    pub(in crate::sema::bodies) fn projection_selection_failure(
        &mut self,
        node: NodeId,
        fallback: &str,
    ) -> Error {
        if fallback == crate::sema::projections::MISSING_IMPLEMENTATION
            && let Kind::Binary {
                op: Punctuation::Plus,
                left,
                right,
            } = self.kind(node)
            && let (Ok(left), Ok(right)) = (self.term(left), self.term(right))
            && let Ok(left) = self.state.infer.resolved(&mut self.facts.types, left)
            && let Ok(right) = self.state.infer.resolved(&mut self.facts.types, right)
            && string_role::borrowed_types(self.facts, left, right)
        {
            return self.error(
                node,
                "string concatenation requires an owned `String` on the left",
            );
        }
        self.error(node, fallback)
    }

    pub(super) fn canonical_trait_failure(
        &mut self,
        node: NodeId,
        predicate: Predicate,
        fallback: &'static str,
    ) -> Error {
        if let Some(message) = self.non_const_impl_diagnostic(node, predicate, fallback) {
            return self.error(node, message);
        }
        match self
            .facts
            .custom_trait_failure(self.report, predicate, fallback)
        {
            Ok(Some(message)) => self.error(node, message),
            Ok(None)
                if self.is_addition(node)
                    && string_role::borrowed_operands(self.facts, predicate) =>
            {
                self.error(
                    node,
                    "string concatenation requires an owned `String` on the left",
                )
            }
            Ok(None) => self.error(node, fallback),
            Err(reason) => self.error(node, format!("{fallback}; diagnostic contract: {reason}")),
        }
    }

    #[cold]
    fn non_const_impl_diagnostic(
        &mut self,
        node: NodeId,
        predicate: Predicate,
        fallback: &str,
    ) -> Option<String> {
        use crate::{
            support::constness::Constness,
            types::{
                infer::{Context, Instantiation},
                parameters::predicates::Bound,
            },
        };
        let (application, effect) = predicate.bound.trait_parts()?;
        if effect == Constness::Ordinary {
            return None;
        }
        let assumptions = self.trait_assumptions(node).ok()?.unwrap_or_default();
        let environment = self.trait_query_environment(node).ok()?;
        let first_region = self.trait_region_start(node).ok()?;
        let caller = Caller::root(&assumptions, environment.as_ref(), first_region);
        let mut context = Context::default();
        let mut substitution = Instantiation::new(&mut context, &self.facts.types, &[]).ok()?;
        let ordinary = Predicate {
            bound: Bound::Trait(application),
            ..predicate
        };
        let goal = context
            .instantiate_predicate(&mut self.facts.types, ordinary, &mut substitution)
            .ok()?;
        let Selection::Proven(evidence) =
            selection::select_available(self.facts, &mut context, &goal, caller, self.availability)
                .ok()?
        else {
            return None;
        };
        let Source::Implementation { owner, .. } = evidence.source else {
            return None;
        };
        self.facts
            .const_impl_diagnostic(self.report, owner, predicate, fallback)
    }
    pub(super) fn suspended_trait_failure(
        &mut self,
        node: NodeId,
        goal: &Goal,
        fallback: &'static str,
    ) -> Error {
        let Some(diagnostic) = self.goal_diagnostic(node, goal) else {
            return self.error(node, fallback);
        };
        let result = self
            .state
            .canonical_trait_inference
            .as_mut()
            .ok_or("diagnostic canonical inference context is missing")
            .and_then(|context| {
                context
                    .resolved_predicate(&mut self.facts.types, goal)
                    .map_err(|_| "diagnostic canonical inputs remain unresolved")
            });
        match result {
            Ok(predicate) => self.canonical_trait_failure(node, predicate, fallback),
            Err(reason) if matches!(diagnostic, GoalDiagnostic::Authored) => {
                self.error(node, format!("{fallback}; diagnostic contract: {reason}"))
            }
            Err(_) => self.error(node, fallback),
        }
    }
    pub(super) fn call_trait_failure(
        &mut self,
        node: NodeId,
        index: usize,
        fallback: &'static str,
    ) -> Error {
        let goal = &self.state.call_types.obligations[index].1;
        let Some(diagnostic) = self.goal_diagnostic(node, goal) else {
            return self.error(node, fallback);
        };
        match self
            .state
            .infer
            .resolved_predicate(&mut self.facts.types, goal)
        {
            Ok(predicate) => self.canonical_trait_failure(node, predicate, fallback),
            Err(_) if matches!(diagnostic, GoalDiagnostic::Authored) => self.error(
                node,
                format!("{fallback}; diagnostic contract: call inputs remain unresolved"),
            ),
            Err(_) => self.error(node, fallback),
        }
    }
    fn goal_diagnostic(&self, node: NodeId, goal: &Goal) -> Option<GoalDiagnostic> {
        let (item, _) = goal.trait_arguments()?;
        if self.facts.has_trait_diagnostic(item) {
            Some(GoalDiagnostic::Authored)
        } else if goal
            .constness()
            .is_some_and(|effect| effect != crate::support::constness::Constness::Ordinary)
        {
            Some(GoalDiagnostic::ConstImplementation)
        } else {
            (self.is_addition(node) && string_role::addition(self.facts, item).is_some())
                .then_some(GoalDiagnostic::StringConcatenation)
        }
    }
    fn is_addition(&self, node: NodeId) -> bool {
        matches!(
            self.kind(node),
            Kind::Binary {
                op: Punctuation::Plus,
                ..
            }
        )
    }
}
