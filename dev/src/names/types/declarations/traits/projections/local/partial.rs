use super::super::super::proof::{has_previewable_result, substitute_condition_type};
use super::{
    Argument, Assumptions, Checker, DefId, DeferredProjection, Failure, Goal, HeaderMatch,
    LocalProjections, ProjectionHeader, Relation, Result, SelectedImpl, Shape, Site, Term, Terms,
    TraitProof, TypeId, Types,
};

impl LocalProjections {
    pub(super) fn preview_inferred_result(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        source: Site,
        (owner, applied): (DefId, &HeaderMatch),
        (result, conditional_shape): (Term, bool),
    ) -> Result<()> {
        if !checker
            .typed
            .traits
            .inferred_impl_parameters
            .as_ref()
            .is_some_and(|plans| plans.contains_key(&owner))
        {
            return Ok(());
        }
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let preview = TraitProof::default().preview_associated_parameters(
            checker,
            source,
            terms,
            assumptions,
            owner,
            &applied.lifetimes,
            &applied.arguments,
        );
        // Retain a usable shape or numeric constraint. Completion still checks the selected
        // parent's premises and publishes their region requirements.
        let retain = matches!(preview, Ok(Some(complete)) if complete || conditional_shape)
            && has_previewable_result(&checker.typed.types, terms, result);
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        preview.map(|_| ())
    }

    // A caller can use the result's structure while its element types are
    // being inferred. The original request still owns the completed proof.
    pub(super) fn partial_projection_result(
        &mut self,
        checker: &mut Checker<'_>,
        (source, nesting): (Site, u32),
        terms: &mut Terms,
        assumptions: Option<&Assumptions>,
        selected: &SelectedImpl,
        template: TypeId,
    ) -> Result<Option<Term>> {
        let mut inputs = Vec::new();
        terms
            .dependencies(
                &checker.typed.types,
                selected.applied.arguments.iter().copied(),
                &mut inputs,
            )
            .map_err(|failure| checker.error(source, failure.message()))?;
        if inputs.is_empty() {
            return Ok(None);
        }
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let proof = self.result_proof.get_or_insert_with(Box::default);
        let result = Self::partial_projection_shape(
            (proof, self.resolve_unbound_impls),
            checker,
            (source, nesting),
            terms,
            assumptions,
            selected,
            template,
        );
        let result = result.and_then(|result| {
            let Some(result) = result else {
                return Ok(None);
            };
            if !terms.preserves_bindings(&checkpoint) {
                return Ok(None);
            }
            // Header matching can introduce impl arguments. The early shape
            // may only use the caller's original inference variables.
            let mut current = Vec::new();
            terms
                .dependencies(
                    &checker.typed.types,
                    [Argument::Type(result)].into_iter(),
                    &mut current,
                )
                .map_err(|failure| checker.error(source, failure.message()))?;
            Ok(current
                .iter()
                .all(|dependency| inputs.binary_search(dependency).is_ok())
                .then_some(result))
        });
        let retain = matches!(result, Ok(Some(_)));
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        result
    }

    fn partial_projection_shape(
        (proof, resolve_unbound_impls): (&mut TraitProof, bool),
        checker: &mut Checker<'_>,
        (source, nesting): (Site, u32),
        terms: &mut Terms,
        assumptions: Option<&Assumptions>,
        selected: &SelectedImpl,
        template: TypeId,
    ) -> Result<Option<Term>> {
        let mut projections = Vec::new();
        let result = substitute_condition_type(
            checker,
            source,
            terms,
            template,
            (
                Some(selected.owner),
                &selected.applied.lifetimes,
                &selected.applied.arguments,
            ),
            Some(&mut projections),
        )?;
        Self::preview_projection_shapes(
            (proof, resolve_unbound_impls),
            checker,
            (source, nesting),
            terms,
            assumptions,
            projections,
        )
        .map(|complete| complete.then(|| terms.find_root(result)))
    }

    pub(in crate::names::types::declarations::traits) fn preview_projection_shapes(
        proof: (&mut TraitProof, bool),
        checker: &mut Checker<'_>,
        site: (Site, u32),
        terms: &mut Terms,
        assumptions: Option<&Assumptions>,
        projections: Vec<DeferredProjection>,
    ) -> Result<bool> {
        if checker.typed.traits.projection_preview_depth == 128 {
            return Ok(false);
        }
        // A member's premise may use another preview to infer a parameter.
        // All such previews share the same bound even with separate proofs.
        checker.typed.traits.projection_preview_depth += 1;
        let result =
            Self::preview_projection_work(proof, checker, site, terms, assumptions, projections);
        checker.typed.traits.projection_preview_depth -= 1;
        result
    }

    fn preview_projection_work(
        (proof, resolve_unbound_impls): (&mut TraitProof, bool),
        checker: &mut Checker<'_>,
        (source, nesting): (Site, u32),
        terms: &mut Terms,
        assumptions: Option<&Assumptions>,
        mut projections: Vec<DeferredProjection>,
    ) -> Result<bool> {
        // Substitution emits a projection's prerequisites before the use.
        // Process newly discovered prerequisites before the remaining uses.
        projections.reverse();
        for _ in 0..128 {
            let Some(projection) = projections.pop() else {
                return Ok(true);
            };
            if projection.depth != 0 || projection.family.is_some() {
                return Ok(false);
            }
            let (_, written) = checker.projection_goal(projection.original);
            let goal = Goal {
                definition: written.definition,
                subject: projection.subject,
                arguments: projection.arguments,
                lifetimes: projection.regions,
                assumption_only: false,
                origin: None,
            };
            let previous = projections.len();
            let types = &checker.typed.types;
            let subject = terms.shape(types, terms.find_root(goal.subject));
            if assumptions
                .is_some_and(|assumptions| assumptions.has_quantified_trait(goal.definition))
            {
                return Ok(false);
            }
            let caller_candidate = assumptions.is_some_and(|assumptions| {
                assumptions.matching(goal.definition).iter().any(|premise| {
                    // A rigid caller receiver cannot match a nominal
                    // adapter even when its type arguments are open.
                    !matches!(
                        (subject, types.get(premise.subject)),
                        (
                            Some(Shape::Aggregate(..)),
                            Shape::Opaque(..) | Shape::Parameter(..)
                        )
                    )
                })
            });
            let projected_receiver = matches!(subject, Some(Shape::Projection(..)));
            let result = if let Some(assumptions) =
                assumptions.filter(|_| caller_candidate || projected_receiver)
            {
                Self::partial_caller_result(
                    checker,
                    (source, nesting),
                    terms,
                    assumptions,
                    (&goal, projection.member),
                )?
            } else {
                None
            };
            let mut selected = None;
            let part = if let Some(result) = result {
                // An exact caller equation already establishes this shape.
                // The surrounding result still owes its full proof.
                result.into()
            } else if let Some(output) =
                checker.authored_resumable_output(terms, projection.member, &goal)
            {
                // A forwarded projection can reuse the frame's open result term.
                output
            } else if caller_candidate {
                return Ok(false);
            } else {
                let Some(implementation) = Self::compatible_implementation(
                    (proof, resolve_unbound_impls, assumptions),
                    checker,
                    terms,
                    (source, nesting),
                    &goal,
                    &mut false,
                )?
                else {
                    return Ok(false);
                };
                let Ok(matched) = proof.projection_header(
                    checker,
                    source,
                    terms,
                    &goal,
                    implementation,
                    ProjectionHeader {
                        nesting,
                        commit: true,
                        shape_only: true,
                        ..ProjectionHeader::default()
                    },
                )?
                else {
                    return Ok(false);
                };
                let Some(definition) = checker
                    .typed
                    .traits
                    .results()?
                    .find_definition(implementation.owner, projection.member)
                else {
                    return Ok(false);
                };
                let template = checker.complete_selected_type(source, definition)?;
                let part = substitute_condition_type(
                    checker,
                    source,
                    terms,
                    template,
                    (
                        Some(implementation.owner),
                        &matched.lifetimes,
                        &matched.arguments,
                    ),
                    Some(&mut projections),
                )?;
                selected = Some((implementation.owner, matched));
                part
            };
            projections[previous..].reverse();
            match terms.relate(
                &checker.typed.types,
                part,
                projection.result,
                Relation::Equal,
                true,
            ) {
                Ok(()) => {}
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(_) => return Ok(false),
            }
            if let (Some(assumptions), Some((owner, matched))) = (assumptions, selected) {
                // The equation can fix an impl parameter used by a premise,
                // including an open callable output in a forwarded result.
                Self::preview_inferred_result(
                    checker,
                    terms,
                    assumptions,
                    source,
                    (owner, &matched),
                    (part, true),
                )?;
            }
        }
        Ok(false)
    }

    fn partial_caller_result(
        checker: &mut Checker<'_>,
        (source, nesting): (Site, u32),
        terms: &mut Terms,
        assumptions: &Assumptions,
        (goal, member): (&Goal, DefId),
    ) -> Result<Option<TypeId>> {
        let Some(application) = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?
        else {
            return Ok(None);
        };
        let shape = Shape::Projection(
            member,
            application.subject,
            application.lifetimes,
            application.arguments,
        );
        let lookup = |assumptions: &Assumptions, types: &Types| {
            types
                .find_shape(shape)
                .and_then(|ty| assumptions.equation_result(types, ty))
        };
        if assumptions.contains(application) {
            return Ok(lookup(assumptions, &checker.typed.types));
        }
        if !matches!(
            checker.typed.types.get(application.subject),
            Shape::Projection(..)
        ) {
            return Ok(None);
        }
        // A projected receiver can have an exact declared result contract
        // even if the caller did not spell that receiver's own bounds.
        let Some(facts) = assumptions
            .projection_result_facts(checker, source, application.subject)?
            .filter(|facts| {
                facts.contains(application) && !facts.has_quantified_trait(goal.definition)
            })
        else {
            return Ok(None);
        };
        let Some(result) = lookup(&facts, &checker.typed.types) else {
            return Ok(None);
        };
        let mut roots = [result];
        assumptions.normalize_equations(checker, source, &mut roots, nesting)?;
        Ok(Some(roots[0]))
    }
}
