use super::{
    Assumptions, BodyProjections, Checker, Class, DefId, Failure, Goal, List, LocalProjections,
    Predicate, ProjectionHeader, Relation, Request, Result, Shape, Site, Term, Terms, TypeId,
    Types,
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
        self.infer_projected_output(
            checker,
            terms,
            assumptions,
            source,
            &goal,
            (member, inputs, expected),
        )
        .map(|matched| matched.then_some(goal))
    }

    pub(in crate::names::types) fn infer_projected_output(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        source: Site,
        goal: &Goal,
        result: (DefId, List, TypeId),
    ) -> Result<bool> {
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let inference = self.pending().match_projected_output(
            checker,
            terms,
            assumptions,
            source,
            goal,
            result,
        );
        let retain = matches!(inference, Ok(true));
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        inference
    }
}

impl LocalProjections {
    pub(in crate::names::types) fn ready_factory_projections(
        &self,
        types: &mut Types,
        terms: &mut Terms,
    ) -> std::result::Result<Vec<u32>, Failure> {
        let mut ready = Vec::new();
        for (index, request) in self.requests.iter().enumerate() {
            if (request.selected.is_none()
                || Self::needs_result_proof(
                    types,
                    terms,
                    request.selected.as_ref(),
                    request.result,
                ))
                && request.nesting == 0
                && request.goal.lifetimes == List::EMPTY
                && terms.variable_class(terms.find_root(request.result)) == Some(Class::Any)
                && request.goal.resolve(types, terms)?.is_some()
            {
                ready.push(crate::arena_index::offset(index));
            }
        }
        Ok(ready)
    }

    pub(in crate::names::types) fn captured_projection(
        &self,
        terms: &Terms,
        result: Term,
    ) -> Option<(DefId, &Goal)> {
        let root = terms.find_root(result);
        if terms.variable_class(root) != Some(Class::Any) {
            return None;
        }
        // The receiver's parameter can already be the representative
        // after unification. Use roots to find the corresponding result.
        let request = self.requests.iter().find(|request| {
            request.selected.is_none()
                && request.nesting == 0
                && request.goal.arguments.is_empty()
                && terms.find_root(request.result) == root
        })?;
        Some((request.declaration, &request.goal))
    }

    // A request retains its original terms even when unification
    // chooses another representative. Path compression in the creator
    // can link them straight to a concrete type. Translate the original
    // names too when resuming the body under a different binder.
    pub(in crate::names::types) fn include_projection_aliases(
        &self,
        terms: &Terms,
        open: &mut Vec<Term>,
    ) {
        let count = open.len();
        for request in &self.requests {
            if request.nesting != 0 || request.selected.is_some() {
                continue;
            }
            for term in [request.goal.subject, request.result] {
                let root = terms.find_root(term);
                if root.concrete().is_none()
                    && open[..count].contains(&root)
                    && !open.contains(&term)
                {
                    open.push(term);
                }
            }
        }
    }

    // An open receiver can have a blanket implementation and a direct
    // public associated equality. Keep the result available for operand
    // inference before selecting either parent.
    pub(super) fn opaque_result_equation(
        checker: &Checker<'_>,
        terms: &Terms,
        goal: &Goal,
        member: DefId,
    ) -> Option<TypeId> {
        let root = terms.find_root(goal.subject);
        if goal.lifetimes != List::EMPTY {
            return None;
        }
        let typed = &checker.typed;
        let Some(Shape::Opaque(id, _, _, _)) = terms.shape(&typed.types, root) else {
            return None;
        };
        checker.opaque_capture_owner(id)?;
        let declaration = typed.opaque_by_id(id);
        declaration.bounds.iter().find_map(|&(_, predicate)| {
            let Predicate::ProjectionEq(projection, result) = predicate else {
                return None;
            };
            matches!(typed.types.get(projection), Shape::Projection(candidate,owner,List::EMPTY,_)
                if candidate == member && owner == declaration.application)
            .then_some(result)
        })
    }

    // A caller can immediately use the declared outer type, even when
    // its element is another projection. The pending request must still
    // prove the parent and equate this shape to its full normalized result.
    pub(super) fn preview_opaque_result(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, member, nesting): (Site, DefId, u32),
        goal: &Goal,
        assumptions: Option<&Assumptions>,
    ) -> Result<Option<Term>> {
        // A tuple pattern in a mapping callback can read one field
        // while another output argument is open. Only preview an
        // explicit tuple equality independent of the enclosing binder.
        if nesting != 0
            && !Self::opaque_result_equation(checker, terms, goal, member)
                .is_some_and(|ty| matches!(checker.typed.types.get(ty), Shape::Tuple(_)))
        {
            return Ok(None);
        }
        let mut nested = Vec::new();
        let result =
            Self::public_result_shape(checker, terms, (source, member), goal, &mut nested)?;
        if nesting != 0
            && let Some(result) = result
            && terms
                .has_free_bound_regions(&checker.typed.types, result)
                .map_err(|failure| checker.error(source, failure.message()))?
        {
            return Ok(None);
        }
        if !nested.is_empty() {
            let checkpoint = terms.checkpoint();
            let types = checker.typed.types.checkpoint();
            let revision = checker.type_publication_revision();
            let preview = Self::preview_projection_shapes(
                (&mut super::TraitProof::default(), false),
                checker,
                (source, 0),
                terms,
                assumptions,
                nested,
            );
            let retain = matches!(preview, Ok(true));
            terms.resolve_checkpoint(checkpoint, retain);
            if !retain && revision == checker.type_publication_revision() {
                checker.typed.types.rewind(types);
            }
            preview?;
        }
        Ok(result)
    }

    pub(super) fn public_result_shape(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, member): (Site, DefId),
        goal: &Goal,
        nested: &mut Vec<super::DeferredProjection>,
    ) -> Result<Option<Term>> {
        if Self::opaque_result_equation(checker, terms, goal, member).is_none() {
            return Ok(None);
        }
        let root = terms.find_root(goal.subject);
        let inferred = !goal.arguments.is_empty()
            && super::TraitProof::infer_opaque_inputs(checker, source, terms, goal, root)?;
        let Some((output, owner, captures)) =
            checker.public_opaque_result(terms, root, member, &goal.arguments, inferred, |_| None)
        else {
            return Ok(None);
        };
        let types = &checker.typed.types;
        // A concrete output such as a byte can type a callback before
        // the producer's error argument and the parent proof settle.
        if matches!(types.get(output), Shape::Primitive(_)) {
            return Ok(Some(output.into()));
        }
        if !matches!(
            types.get(output),
            Shape::Aggregate(..) | Shape::Tuple(..) | Shape::Parameter(..) | Shape::Projection(..)
        ) || types.has_regions(output)
        {
            return Ok(None);
        }
        let captures = terms.item_arguments(types, root, captures);
        if let Shape::Parameter(parameter, _) = types.get(output) {
            return Ok(
                match checker.generics.argument(owner, captures, parameter) {
                    Some(super::Argument::Type(argument)) => Some(argument),
                    _ => None,
                },
            );
        }
        let arguments = captures.to_vec();
        let result = super::super::super::proof::substitute_condition_type(
            checker,
            source,
            terms,
            output,
            (Some(owner), &[], &arguments),
            Some(nested),
        )?;
        Ok(Some(result))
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

    // A blanket implementation can supply an associated type before
    // all captures of its opaque receiver are known. Its conditions can
    // use the receiver's public bounds only once those captures settle.
    pub(super) fn wait_for_opaque_parent(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &mut Assumptions,
        request: &Request,
    ) -> Result<bool> {
        let subject = request.goal.subject;
        let Some(super::Selected::Implemented(selected)) = &request.selected else {
            return Ok(false);
        };
        if subject.concrete().is_some()
            || selected.caller_proves
            || !matches!(
                terms.shape(&checker.typed.types, terms.find_root(subject)),
                Some(Shape::Opaque(..))
            )
        {
            return Ok(false);
        }
        let mut known = terms
            .finish_known(&mut checker.typed.types, subject)
            .map_err(|failure| checker.error(request.site, failure.message()))?;
        if known.is_none() && request.nesting == 0 {
            // A blanket implementation may require FnMut(I) -> T. Matching
            // that public signature can settle the producer's remaining
            // captures. Prove the full parent once they are known.
            Self::preview_inferred_result(
                checker,
                terms,
                assumptions,
                (request.site, request.nesting),
                (selected.owner, &selected.applied),
                (request.result, true),
            )?;
            known = terms
                .finish_known(&mut checker.typed.types, subject)
                .map_err(|failure| checker.error(request.site, failure.message()))?;
        }
        let Some(ty) = known else {
            return Ok(true);
        };
        assumptions.extend_opaque_contract(checker, request.site, ty)?;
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

    fn match_projected_output(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        source: Site,
        goal: &Goal,
        (member, inputs, expected): (DefId, List, TypeId),
    ) -> Result<bool> {
        let mut output = checker.authored_resumable_output(terms, member, goal);
        // A forwarded producer can expose the remaining arguments through
        // its public equations. Match those before considering blanket
        // implementations, without inspecting the producer's hidden type.
        if output.is_none()
            && checker.typed.types.arguments.family_arguments(inputs) == (List::EMPTY, List::EMPTY)
            && !checker.typed.types.has_regions(expected)
            && !checker.typed.types.contains_projection(expected)
        {
            output = Self::preview_opaque_result(
                checker,
                terms,
                (source, member, 0),
                goal,
                Some(assumptions),
            )?;
        }
        if let Some(output) = output {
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
        if types.contains_projection(expected)
            && !matches!(types.get(expected), Shape::Projection(_, receiver, ..)
                if matches!(types.get(receiver), Shape::Parameter(..)))
        {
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
