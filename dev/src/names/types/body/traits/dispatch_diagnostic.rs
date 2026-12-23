use super::{
    Argument, Body, Class, ConstArgument, ExpansionError, Failure, Goal, GoalOrigin, Outcome,
    Predicate, Relation, Shape, Site, Syntax, Term, TraitProof, UNSATISFIED, declarations, store,
};
use crate::names::external::CallTrait;

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn callable_proof_failure(
        &self,
        source: Site,
        fallback: &'static str,
    ) -> ExpansionError {
        let message = if self.scratch.trait_work.proof.callable_lifetime_mismatch {
            crate::names::types::regions::OUTLIVES
        } else {
            fallback
        };
        self.checker.error(source, message)
    }

    // A projection on an opaque result can stall on a bound of one of
    // the producer's arguments. Identify that parent only when the same
    // trait and all its inputs are already known and the opaque captures
    // the exact term of the pending obligation.
    pub(in crate::names::types::body) fn unresolved_opaque_parent(
        &mut self,
        goal: &Goal,
    ) -> Option<ExpansionError> {
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let subject = terms.find_root(goal.subject);
        let Shape::Opaque(_, _, _, args) = terms.shape(types, subject)? else {
            return None;
        };
        if goal.arguments.is_empty() {
            return None;
        }
        let inputs = terms.item_arguments(types, subject, args);
        let same_argument = |(a, b): (&Argument, &Argument)| {
            let (Argument::Type(left), Argument::Type(right)) = (*a, *b) else {
                return false;
            };
            let root = terms.find_root(left);
            root.concrete().is_some() && root == terms.find_root(right)
        };
        let pending_parent = |(source, parent): &(Site, Goal)| {
            if parent.definition != goal.definition
                || parent.lifetimes != goal.lifetimes
                || parent.arguments.len() != goal.arguments.len()
                || !parent
                    .arguments
                    .iter()
                    .zip(&goal.arguments)
                    .all(same_argument)
            {
                return None;
            }
            let arg = terms.find_root(parent.subject);
            let Shape::Aggregate(owner, ..) = terms.shape(types, arg)? else {
                return None;
            };
            inputs
                .iter()
                .any(|&input| matches!(input, Argument::Type(ty) if terms.find_root(ty) == arg))
                .then_some((*source, owner, arg))
        };
        let (site, owner, argument) = self
            .scratch
            .trait_work
            .unsettled_uses()
            .find_map(pending_parent)?;
        let source = self
            .scratch
            .trait_work
            .call_inputs
            .as_ref()
            .and_then(|inputs| inputs.subject(site, argument, &mut self.scratch.terms))
            .unwrap_or(site);
        let graph = self.checker.graph;
        let name = |id| graph.names.get(graph.def(id).name);
        Some(self.checker.error(
            source,
            format!(
                "cannot satisfy the `{}` trait bound for `{}`",
                name(goal.definition),
                name(owner)
            ),
        ))
    }

    pub(in crate::names::types::body) fn unresolved_callable_result(
        &mut self,
        result: Term,
    ) -> Option<ExpansionError> {
        if !self.checker.for_lowir {
            return None;
        }
        let terms = &self.scratch.terms;
        let result = terms.find_root(result);
        let work = &self.scratch.trait_work;
        // A consumer cannot proceed without the type. Look only for a
        // callable goal that actually determines this result term.
        let (source, goal) = work
            .pending
            .iter()
            .chain(
                work.readiness
                    .iter()
                    .flat_map(|work| &work.blocked)
                    .filter_map(|entry| entry.as_ref().map(|(goal, _)| goal)),
            )
            .find(|(_, goal)| {
                self.callable_requirement_signature(goal)
                    .is_some_and(|(_, shape)| {
                        matches!(shape, Shape::Function { result: output, .. }
                        if terms.find_root(output) == result)
                    })
            })?;
        let (source, goal) = (*source, goal.clone());
        Some(self.diagnose_callable_requirement(source, &goal, UNSATISFIED, true))
    }

    fn callable_requirement_signature(&self, goal: &Goal) -> Option<(Term, Shape<Term>)> {
        self.checker.graph.call_trait(goal.definition)?;
        let [Argument::Type(signature)] = goal.arguments[..] else {
            return None;
        };
        let terms = &self.scratch.terms;
        let signature = terms.find_root(signature);
        let shape = terms.shape(&self.checker.typed.types, signature)?;
        Some((signature, shape))
    }

    pub(super) fn unsatisfied_obligation(
        &mut self,
        site: Site,
        goal: &Goal,
        first_negative: bool,
        first_opaque: bool,
    ) -> ExpansionError {
        let message = if first_negative {
            "negative implementation cannot become positive trait evidence"
        } else if first_opaque && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. })) {
            Failure::OpaqueProjection.message()
        } else if matches!(
            goal.origin,
            Some(
                GoalOrigin::Annotation
                    | GoalOrigin::Callable { .. }
                    | GoalOrigin::EarlyConstantType
            )
        ) {
            "user trait obligation requires a matching assumption or implementation"
        } else {
            UNSATISFIED
        };
        self.diagnose_callable_requirement(site, goal, message, false)
    }

    fn diagnose_callable_requirement(
        &mut self,
        source: Site,
        goal: &Goal,
        fallback: &'static str,
        needs_shape: bool,
    ) -> ExpansionError {
        let operator_result = matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            && self
                .checker
                .graph
                .operator_trait(goal.definition)
                .is_some_and(|header| header.output.is_some());
        let message = if operator_result && fallback == UNSATISFIED {
            declarations::traits::projections::MISSING_VALIDATED_IMPLEMENTATION
        } else if self.checker.for_lowir && goal.origin.is_none() {
            self.callable_output_failure(source, goal, needs_shape)
                .or_else(|| self.failed_callable_projection_parent(source, goal))
                .unwrap_or(fallback)
        } else {
            fallback
        };
        let graph = self.checker.graph;
        let body = self.regions.root;
        if fallback == UNSATISFIED
            && graph.source_client()
            && graph.def(goal.definition).site.is_none()
            && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            && matches!(graph.syntax(source), Syntax::Qualified(_, Some(_), _))
        {
            return self.checker.trait_failure(
                body,
                goal,
                &mut self.scratch.terms,
                "trait callable requires an unambiguous concrete implementation",
            );
        }
        let source = if message == "incompatible types"
            && super::super::super::regions::tail_expression(graph, body) == source
        {
            body
        } else if self.checker.for_lowir
            && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            && matches!(
                graph.syntax(source),
                Syntax::Path(..) | Syntax::Qualified(..)
            )
        {
            super::super::super::regions::tail_call_operand(graph, body, source).unwrap_or(source)
        } else {
            source
        };
        self.checker
            .trait_failure(source, goal, &mut self.scratch.terms, message)
    }

    fn failed_callable_projection_parent(
        &mut self,
        source: Site,
        goal: &Goal,
    ) -> Option<&'static str> {
        let (_, item) = *self
            .scratch
            .generic_items
            .iter()
            .find(|(site, _)| *site == source)?;
        let (item, Some(Shape::Item(def, _, arguments, _))) = self.shape(item) else {
            return None;
        };
        let specialized = self.scratch.generic_predicates.get(&(source, def));
        let declared = self.checker.owner_predicates(def);
        let predicates = specialized
            .iter()
            .flat_map(|predicates| predicates.iter().copied())
            .chain(
                declared
                    .iter()
                    .filter(|_| specialized.is_none())
                    .map(|&(_, predicate)| predicate),
            );
        let mut projections = predicates
            .filter_map(|predicate| match predicate {
                Predicate::ProjectionEq(left, _)
                    if self.checker.projection_goal(left).1.definition == goal.definition =>
                {
                    Some(left)
                }
                _ => None,
            })
            .peekable();
        projections.peek()?;
        let projections: Vec<_> = projections.collect();
        let terms = &mut self.scratch.terms;
        let types = &mut self.checker.typed.types;
        let failed = goal.resolve(types, terms).ok()??;
        let actuals = terms.item_arguments(types, item, arguments).to_vec();
        let mut closed = Vec::with_capacity(actuals.len());
        for argument in actuals {
            closed.push(match argument {
                Argument::Type(ty) => Argument::Type(terms.finish_known(types, ty).ok()??.into()),
                Argument::Const(value) => match terms.const_root(value) {
                    ConstArgument::Infer(_) => return None,
                    value => Argument::Const(value),
                },
            });
        }
        // The selected callable requires this trait to normalize an actual
        // associated type. Identify the exact application on the failure
        // path so ordinary calls need no extra retained proof state.
        for projection in projections {
            let Ok((projection, _)) =
                self.instantiate_callable_equality(source, def, &closed, projection, projection)
            else {
                continue;
            };
            if self.checker.projection_goal(projection).1 == failed {
                return Some("associated type requires an unambiguous validated implementation");
            }
        }
        None
    }

    fn callable_output_failure(
        &mut self,
        source: Site,
        goal: &Goal,
        needs_shape: bool,
    ) -> Option<&'static str> {
        let (
            signature,
            Shape::Function {
                binders: 0,
                parameters,
                result,
                unsafe_: false,
                abi,
                variadic,
            },
        ) = self.callable_requirement_signature(goal)?
        else {
            return None;
        };
        let terms = &mut self.scratch.terms;
        terms.shape(&self.checker.typed.types, terms.find_root(goal.subject))?;
        let checkpoint = terms.checkpoint();
        let outcome = (|| {
            let types = &mut self.checker.typed.types;
            let count = terms.list_len(types, signature, parameters);
            let mut inputs = Vec::with_capacity(count);
            let mut projected = false;
            for index in 0..count {
                let input = terms.list_child(types, signature, parameters, index);
                let input = terms.finish_known(types, input).ok()??;
                projected |= types.contains_projection(input);
                inputs.push(input.into());
            }
            let opaque = matches!(
                terms.shape(types, terms.find_root(goal.subject)),
                Some(Shape::Opaque(..))
            );
            let output = terms.variable(Class::Any);
            let signature = terms.defer_structure(
                Shape::Function {
                    binders: 0,
                    parameters: store::List::EMPTY,
                    result: output,
                    unsafe_: false,
                    abi,
                    variadic,
                },
                &inputs,
            );
            let definition =
                self.checker.graph.call_traits.as_ref()?.definitions[CallTrait::Once as usize];
            let query = Goal {
                definition,
                arguments: vec![Argument::Type(signature)],
                ..*goal
            };
            // Determine which requirement failed using the same argument
            // tuple. The diagnostic probe contributes no caller equations.
            let mut solver = TraitProof::default();
            let assumptions = &self.scratch.trait_work.assumptions;
            let witness = Some(self.regions.next);
            let proof = solver
                .prove(self.checker, source, terms, assumptions, &query, witness)
                .ok()?;
            match proof {
                Outcome::Missing if needs_shape || !projected || !opaque => {
                    Some("associated type requires an unambiguous validated implementation")
                }
                Outcome::Proven(_) => match terms.relate(
                    &self.checker.typed.types,
                    output,
                    result,
                    Relation::TraitEqual,
                    true,
                ) {
                    Err(Failure::Mismatch) => {
                        let permitted = goal.definition == definition
                            || matches!(
                                solver
                                    .prove(
                                        self.checker,
                                        source,
                                        terms,
                                        assumptions,
                                        &Goal {
                                            definition: goal.definition,
                                            ..query
                                        },
                                        witness,
                                    )
                                    .ok()?,
                                Outcome::Proven(_)
                            );
                        permitted.then_some("incompatible types")
                    }
                    _ => None,
                },
                _ => None,
            }
        })();
        terms.resolve_checkpoint(checkpoint, false);
        outcome
    }
}
