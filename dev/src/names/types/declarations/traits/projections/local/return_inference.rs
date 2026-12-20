use super::{
    Assumptions, BodyProjections, Checker, DefId, Failure, Goal, List, LocalProjections, Predicate,
    ProjectionHeader, Relation, Request, Result, Shape, Site, Term, Terms, TypeId,
};
use crate::names::types::declarations::generics::substitute::Substitute;

impl BodyProjections {
    pub(in crate::names::types) fn infer_opaque_output(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        source: Site,
        subject: Term,
        (projection, expected): (TypeId, TypeId),
    ) -> Result<Option<Goal>> {
        let Shape::Projection(member, _, lifetimes, inputs) = checker.typed.types.get(projection)
        else {
            unreachable!();
        };
        let goal = Goal {
            definition: checker.typed.types.declaring_trait(member),
            assumption_only: false,
            origin: None,
            subject,
            lifetimes,
            arguments: checker.typed.types.arguments.get(inputs).to_vec(),
        };
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let inference = self.pending().match_opaque_output(
            checker,
            terms,
            assumptions,
            source,
            &goal,
            (member, inputs, expected),
        );
        let retain = matches!(inference, Ok(true));
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        inference.map(|matched| matched.then_some(goal))
    }
}

impl LocalProjections {
    // An open receiver can have a blanket implementation and a direct
    // public associated equality. Keep the result available for operand
    // inference before selecting either parent.
    pub(super) fn awaits_opaque_result(
        checker: &Checker<'_>,
        terms: &Terms,
        goal: &Goal,
        member: DefId,
    ) -> bool {
        let root = terms.find_root(goal.subject);
        if root.concrete().is_some() || goal.lifetimes != List::EMPTY {
            return false;
        }
        let typed = &checker.typed;
        let Some(Shape::Opaque(id, _, List::EMPTY, _)) = terms.shape(&typed.types, root) else {
            return false;
        };
        let declaration = typed.opaque_by_id(id);
        declaration.parent.is_none() && declaration.bounds.iter().any(|&(_, predicate)| {
            let Predicate::ProjectionEq(projection, _) = predicate else {
                return false;
            };
            matches!(typed.types.get(projection), Shape::Projection(candidate,owner,List::EMPTY,_)
                if candidate == member && owner == declaration.application)
        })
    }

    // The child shares inference variables with its creator. Its own
    // projections stay in the child's scope and are checked on resumption.
    pub(in crate::names::types) fn infer_captured_receivers(
        &self,
        checker: &Checker<'_>,
        terms: &mut Terms,
    ) -> Result<()> {
        for request in &self.requests {
            if request.selected.is_none() {
                Self::infer_opaque_receiver(checker, terms, request)?;
            }
        }
        Ok(())
    }

    // A method result can determine a capture of its opaque receiver.
    // Project only direct public equalities. Leave the requirement
    // pending until the full projection and parent goal are proven.
    fn infer_opaque_receiver(
        checker: &Checker<'_>,
        terms: &mut Terms,
        request: &Request,
    ) -> Result<bool> {
        let goal = &request.goal;
        if terms.find_root(goal.subject).concrete().is_none()
            && goal.lifetimes == List::EMPTY
            && let Some(actual) = terms.find_root(request.result).concrete()
            && let Some(capture) = checker.opaque_result_capture(
                terms,
                goal.subject,
                request.declaration,
                &goal.arguments,
                |_| None,
            )
            && terms.variable_class(terms.find_root(capture)) == Some(super::Class::Any)
            && !checker.typed.types.has_regions(actual)
            && !checker.typed.types.contains_projection(actual)
        {
            terms
                .relate(
                    &checker.typed.types,
                    capture,
                    actual.into(),
                    Relation::Equal,
                    true,
                )
                .map_err(|failure| checker.error(request.site, failure.message()))?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn prepare_opaque_projection(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &mut Assumptions,
        request: &Request,
    ) -> Result<bool> {
        let goal = &request.goal;
        if !matches!(
            terms.shape(&checker.typed.types, terms.find_root(goal.subject)),
            Some(Shape::Opaque(..))
        ) {
            return Ok(false);
        }
        let inferred = Self::infer_opaque_receiver(checker, terms, request)?;
        if let Some(subject) = terms
            .finish_known(&mut checker.typed.types, goal.subject)
            .map_err(|failure| checker.error(request.site, failure.message()))?
        {
            assumptions.extend_opaque_contract(checker, request.site, subject)?;
        }
        Ok(inferred)
    }

    fn match_opaque_output(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        source: Site,
        goal: &Goal,
        (member, inputs, expected): (DefId, List, TypeId),
    ) -> Result<bool> {
        if let Some(output) = checker.authored_resumable_output(terms, member, goal) {
            return match terms.relate(
                &checker.typed.types,
                output,
                expected.into(),
                Relation::Equal,
                false,
            ) {
                Ok(()) => Ok(true),
                Err(Failure::Budget) => Err(checker.error(source, Failure::Budget.message())),
                Err(_) => Ok(false),
            };
        }
        // A blanket impl can match the hidden type's shape even when
        // the caller's bounds rule it out. Use the same premise check
        // as ordinary projections before inferring from the sole result.
        let Some(implementation) = Self::compatible_implementation(
            (
                &mut self.proof,
                self.resolve_unbound_impls,
                Some(assumptions),
            ),
            checker,
            terms,
            (source, 0),
            goal,
            &mut false,
        )?
        else {
            return Ok(false);
        };
        let Ok(mut applied) = self.proof.projection_header(
            checker,
            source,
            terms,
            goal,
            implementation,
            ProjectionHeader {
                commit: true,
                ..ProjectionHeader::default()
            },
        )?
        else {
            return Ok(false);
        };
        let owner = implementation.owner;
        let Some(definition) = checker
            .typed
            .traits
            .results()?
            .find_definition(owner, member)
        else {
            return Ok(false);
        };
        let template = checker.complete_selected_type(source, definition)?;
        let types = &mut checker.typed.types;
        if types.contains_projection(expected) {
            return Ok(false);
        }
        let (family_regions, family_arguments) = types.arguments.family_arguments(inputs);
        let family_arguments = types.arguments.get(family_arguments).to_vec();
        let header_regions = applied.lifetimes.len();
        applied
            .lifetimes
            .extend_from_slice(types.region_lists.get(family_regions));
        let generics = &checker.generics;
        let mut projections = Vec::new();
        let result = Substitute::new(types, terms, checker.graph, source, |parameter| {
            generics
                .argument(owner, &applied.arguments, parameter)
                .or_else(|| generics.argument(definition, &family_arguments, parameter))
        })
        .with_region_arguments(&applied.lifetimes)
        .collect_projections(&mut projections)
        .apply(template)?;
        applied.lifetimes.truncate(header_regions);
        // This is an inference hint from a uniquely matched definition.
        // The defining body's normal proof validates the selected parent,
        // the family prerequisites, and the output equality.
        match terms.relate(types, result, expected.into(), Relation::Equal, false) {
            Ok(()) => {
                // An associated result may determine an impl argument used
                // only by its premises. Use this header's arguments so the
                // expected result reaches any open callable output.
                Self::preview_inferred_result(
                    checker,
                    terms,
                    assumptions,
                    (source, 0),
                    (owner, &applied),
                    (result, false),
                )?;
                if projections.is_empty() {
                    Ok(true)
                } else {
                    Self::preview_projection_shapes(
                        (&mut self.proof, self.resolve_unbound_impls),
                        checker,
                        (source, 0),
                        terms,
                        Some(assumptions),
                        projections,
                    )
                }
            }
            Err(Failure::Budget) => Err(checker.error(source, Failure::Budget.message())),
            Err(_) => Ok(false),
        }
    }
}
