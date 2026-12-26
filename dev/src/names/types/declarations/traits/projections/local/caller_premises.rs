use super::super::super::proof::compatible_arguments;
use super::{
    Application, Assumptions, Checker, DefId, Evidence, Goal, GoalOrigin, HeaderScope,
    LocalProjections, Missing, Outcome, ProjectionScope, Result, Selected, Shape, Site, Syntax,
    Term, Terms, regions,
};

impl LocalProjections {
    // A sole visible implementation cannot fix an unknown receiver until
    // the invocation's operands have had a chance to supply its type.
    pub(super) fn awaits_call_operands(
        checker: &mut Checker<'_>,
        terms: &Terms,
        (site, declaration, nesting): (Site, DefId, u32),
        goal: &Goal,
        scope: &HeaderScope<'_>,
        assumptions: Option<&Assumptions>,
    ) -> Result<bool> {
        if !checker.for_lowir {
            return Ok(false);
        }
        // A callback can determine every capture before its enclosing
        // method publishes the opaque receiver's public bounds. Defer
        // that receiver, too, before considering a blanket impl.
        let subject = terms.find_root(goal.subject);
        if let Some(ty) = subject.concrete() {
            return Ok(matches!(checker.typed.types.get(ty), Shape::Opaque(..))
                && assumptions.is_some_and(|facts| !facts.has_opaque_contract(ty))
                && Self::opaque_result_equation(checker, terms, goal, declaration).is_some()
                && checker.has_blanket_candidate(site, goal.definition)?);
        }
        // The declared equality can mention captured lifetimes. Wait
        // for the complete contract in that case as well, even when
        // the open shape cannot yet substitute those regions.
        Ok(nesting == 0
            && Self::opaque_result_equation(checker, terms, goal, declaration).is_some()
            && (scope.publish.is_some()
                || matches!(terms.shape(&checker.typed.types,subject),Some(Shape::Opaque(_, _, captures, _)) if captures != super::List::EMPTY)
                || checker
                    .public_opaque_result(
                        terms,
                        subject,
                        declaration,
                        &goal.arguments,
                        false,
                        |_| None,
                    )
                    .is_some())
            || scope.publish.is_some()
                && matches!(scope.kind, ProjectionScope::Opened)
                && matches!(
                    checker.syntax(site),
                    Syntax::Call(..) | Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
                )
                && terms
                    .shape(&checker.typed.types, terms.find_root(goal.subject))
                    .is_none())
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
        // A higher-ranked bound can supply the associated result once
        // the call determines its borrowed operand. Keep a blanket impl
        // from fixing the result while that argument is still open.
        let quantified = assumptions
            .quantified_receivers(types, subject)
            .map(|(premise, _)| premise);
        let waits = premises.iter().copied().chain(quantified).any(|premise| {
            premise.definition == goal.definition
                && compatible_arguments(types, terms, premise.arguments, None, &goal.arguments)
        }) || assumptions.has_quantified_reference_premise(types, terms, subject, goal);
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

    pub(super) fn select_caller_request(
        &mut self,
        (checker, terms): (&mut Checker<'_>, &mut Terms),
        (site, nesting, declaration): (Site, u32, DefId),
        (goal, assumptions): (&Goal, Option<&Assumptions>),
        scope: &mut HeaderScope<'_>,
        (application, caller_application, mut captured): (
            Option<Application>,
            Option<Application>,
            Option<regions::substitute::Substituter>,
        ),
        (inferred_assumption, quantified_parent, bound_receiver): (bool, bool, bool),
    ) -> Result<std::ops::ControlFlow<Option<(Selected, Term)>>> {
        if let Some(assumptions) = assumptions
            && (inferred_assumption
                || caller_application.is_some_and(|application| {
                    quantified_parent
                        || bound_receiver
                        || !assumptions
                            .subject_premises(checker, application.subject, goal.definition)
                            .is_empty()
                }))
        {
            let mut query = caller_application.map_or_else(
                || goal.clone(),
                |application| Goal::from_application(&checker.typed.types, application),
            );
            query.assumption_only = true;
            if scope.annotation.is_some() && quantified_parent {
                query.origin = Some(GoalOrigin::ProjectionAnnotation);
            } else if inferred_assumption {
                query.origin = Some(GoalOrigin::InferredProjection);
            }
            match self
                .proof
                .prove(checker, site, terms, assumptions, &query, None)?
            {
                Outcome::Proven(Evidence::Assumed(matched)) => {
                    let application = if let Some(application) = application {
                        application
                    } else {
                        let Some(application) = goal
                            .resolve(&mut checker.typed.types, terms)
                            .map_err(|failure| checker.error(site, failure.message()))?
                        else {
                            return Ok(std::ops::ControlFlow::Break(None));
                        };
                        application
                    };
                    let ty = Self::original(checker, declaration, matched);
                    let mut result = [ty];
                    if matches!(query.origin, Some(GoalOrigin::ProjectionAnnotation))
                        && let (Some(annotation), Some(unit), Some(premise)) = (
                            scope.annotation,
                            scope.unit.as_deref_mut(),
                            self.proof.annotation_premise(),
                        )
                    {
                        result[0] = self
                            .annotation_comparisons
                            .get_or_insert_with(Box::default)
                            .resolve(
                                checker,
                                unit,
                                assumptions,
                                (site, annotation, declaration),
                                premise,
                                ty,
                            )?;
                        let original = Self::original(checker, declaration, application);
                        checker
                            .typed
                            .retain_normalized_node(site, original, result[0]);
                    } else {
                        let caller_depth = if captured.is_some() { 0 } else { nesting };
                        assumptions.normalize_equations(
                            checker,
                            site,
                            &mut result,
                            caller_depth,
                        )?;
                    }
                    // Bounds on a family belong to its declaration in
                    // the caller's scope. Select the member there, before
                    // moving the result back inside the callback's binder.
                    let caller_member = bound_receiver && captured.is_some();
                    if caller_member {
                        let term = self.normalize_local_result(
                            checker,
                            site,
                            (Some(assumptions), scope.unit.as_deref_mut()),
                            (0, false),
                            result[0].into(),
                        )?;
                        result[0] = term.concrete().ok_or(Missing("normalized family member"))?;
                    }
                    let mut equalities = std::mem::take(&mut self.proof.equalities);
                    if let Some(substitute) = &mut captured {
                        use regions::substitute::shift;
                        result[0] = substitute.lift_free_regions(
                            &mut checker.typed.types,
                            result[0],
                            nesting,
                        );
                        for (left, right) in &mut equalities {
                            *left = shift(*left, nesting);
                            *right = shift(*right, nesting);
                        }
                    }
                    // A public bound can include an equality on this very
                    // result. Normalize it before the result reaches a method.
                    let receiver = checker.typed.types.get(application.subject);
                    let normalized = if !caller_member
                        && (bound_receiver || matches!(receiver, Shape::Opaque(..)))
                    {
                        self.normalize_local_result(
                            checker,
                            site,
                            (Some(assumptions), scope.unit.as_deref_mut()),
                            (nesting, false),
                            result[0].into(),
                        )?
                    } else {
                        result[0].into()
                    };
                    let selected = Selected::Assumed {
                        application,
                        equalities,
                        quantified_result: (checker.inspect_traits
                            && quantified_parent
                            && !assumptions.contains(matched))
                        .then_some(result[0]),
                    };
                    return Ok(std::ops::ControlFlow::Break(Some((selected, normalized))));
                }
                Outcome::Missing => {}
                _ => return Ok(std::ops::ControlFlow::Break(None)),
            }
        }
        if nesting != 0
            && caller_application.is_none()
            && quantified_parent
            && let (Some(assumptions), Some(application)) = (assumptions, application)
            && let Some(selected) = self.select_quantified_under_binder(
                (checker, terms),
                (site, nesting, declaration),
                (assumptions, application),
                scope,
                bound_receiver,
            )?
        {
            return Ok(std::ops::ControlFlow::Break(Some(selected)));
        }
        Ok(std::ops::ControlFlow::Continue(()))
    }

    /// A projection inside a callable signature can depend on lifetimes
    /// introduced by that callable's own binder, which cannot be rebased
    /// into the caller's scope. A higher-ranked caller bound can still
    /// satisfy that projection under the callable's binders.
    fn select_quantified_under_binder(
        &mut self,
        (checker, terms): (&mut Checker<'_>, &mut Terms),
        (site, nesting, declaration): (Site, u32, DefId),
        (assumptions, application): (&Assumptions, Application),
        scope: &mut HeaderScope<'_>,
        bound_receiver: bool,
    ) -> Result<Option<(Selected, Term)>> {
        let Some(matched) = self.proof.prove_quantified_assumption_under_binders(
            checker,
            site,
            terms,
            assumptions,
            application,
            nesting,
        )?
        else {
            return Ok(None);
        };
        let ty = Self::original(checker, declaration, matched);
        let mut result = [ty];
        assumptions.normalize_equations(checker, site, &mut result, nesting)?;
        let equalities = std::mem::take(&mut self.proof.equalities);
        let receiver = checker.typed.types.get(application.subject);
        let normalized = if bound_receiver || matches!(receiver, Shape::Opaque(..)) {
            self.normalize_local_result(
                checker,
                site,
                (Some(assumptions), scope.unit.as_deref_mut()),
                (nesting, false),
                result[0].into(),
            )?
        } else {
            result[0].into()
        };
        let selected = Selected::Assumed {
            application,
            equalities,
            quantified_result: checker.inspect_traits.then_some(result[0]),
        };
        Ok(Some((selected, normalized)))
    }
}
