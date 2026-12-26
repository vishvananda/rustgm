use super::super::super::proof::{has_previewable_result, substitute_condition_type};
use super::{
    Argument, Assumptions, Checker, DefId, DeferredProjection, Failure, Goal, HeaderMatch, List,
    LocalProjections, Predicate, ProjectionHeader, Relation, Result, SelectedImpl, Shape, Site,
    Term, Terms, TraitProof, TypeId, Types,
};
use crate::fasthash::HashSet;
use crate::names::types::store;
use crate::names::types::terms::Class;
use std::num::NonZeroU32;

impl LocalProjections {
    pub(in crate::names::types) fn subject_projections(
        &self,
        terms: &Terms,
        subject: Term,
    ) -> Result<Vec<u32>> {
        let mut indices = Vec::new();
        for (index, request) in self.requests.iter().enumerate() {
            if request.nesting == 0
                && request.selected.is_none()
                && terms.find_root(request.goal.subject) == subject
            {
                indices.push(u32::try_from(index)?);
            }
        }
        Ok(indices)
    }

    // A field of a collected item can be the first use that needs
    // the shape of a mapped result. The collection's element variable
    // may have become the representative after the map was selected.
    pub(in crate::names::types) fn field_projection(
        &self,
        types: &Types,
        terms: &mut Terms,
        owner: Term,
        end: usize,
    ) -> std::result::Result<Option<usize>, Failure> {
        let owner = terms.find_root(owner);
        for (index, request) in self.requests[..end].iter().enumerate().rev() {
            if terms.find_root(request.result) == owner {
                if matches!(request.selected, Some(super::Selected::Implemented(_))) {
                    return Ok(Some(index));
                }
                if request.selected.is_none() && request.nesting == 0 {
                    // A known nominal head can select the result before all
                    // its arguments are fixed. For example, RangeFrom<_>
                    // can reveal a slice to the next method in a chain.
                    let subject = terms.find_root(request.goal.subject);
                    if subject.concrete().is_some()
                        || matches!(terms.shape(types, subject), Some(Shape::Aggregate(..)))
                    {
                        return Ok(Some(index));
                    }
                }
            } else if Self::open_callback_result(types, terms, request)
                && terms.mentions(types, owner, request.result)?
            {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    // Collection may have supplied the outer constructors of an item
    // before the callback's output was proved. A pattern can then ask
    // for a method on a still unknown type inside those constructors.
    pub(super) fn open_callback_result(
        types: &Types,
        terms: &Terms,
        request: &super::Request,
    ) -> bool {
        request.nesting == 0
            && terms.find_root(request.result).concrete().is_none()
            && matches!(&request.selected, Some(super::Selected::Implemented(selected))
                if Self::has_callback_argument(types, terms, &selected.applied))
    }

    pub(super) fn has_callback_argument(
        types: &Types,
        terms: &Terms,
        applied: &HeaderMatch,
    ) -> bool {
        // A generic function item can relay an open input as its
        // associated output. Preserve that link when a mapper supplies
        // the input type before a later method call.
        // The caller's collection can determine a callback's error
        // type whether the iterator takes the closure by value or by
        // reference. Stay linked to its output while proof is pending.
        applied.arguments.iter().any(|arg| {
            let Argument::Type(ty) = *arg else {
                return false;
            };
            let referent = match terms.shape(types, terms.find_root(ty)) {
                Some(Shape::Reference(_, _, referent)) => referent,
                Some(Shape::Closure(..) | Shape::Item(..)) => return true,
                _ => return false,
            };
            matches!(
                terms.shape(types, terms.find_root(referent)),
                Some(Shape::Closure(..))
            )
        })
    }

    // A partially inferred opaque value exposes a callable head
    // only through its declared bounds. Other opaque values must
    // keep their own associated equalities ahead of blanket impls.
    pub(super) fn fixed_projection_head(
        checker: &Checker<'_>,
        terms: &mut Terms,
        subject: Term,
        (site, nesting): (Site, u32),
    ) -> Result<bool> {
        // A receiver under a callable binder may still gain a caller
        // borrow. Wait for substitution to lift that borrow before
        // extracting a projected component of the receiver.
        if nesting != 0
            && terms
                .has_free_bound_regions(&checker.typed.types, subject)
                .map_err(|failure| checker.error(site, failure.message()))?
        {
            return Ok(false);
        }
        let mut shape = terms.shape(&checker.typed.types, terms.find_root(subject));
        if let Some(Shape::Opaque(id, ..)) = shape {
            let decl = checker.typed.opaque_by_id(id);
            return Ok(checker
                .contextual_call_signature(
                    decl.bounds.iter().map(|&(_, predicate)| predicate),
                    |ty| ty == decl.application,
                )
                .is_some());
        }
        while let Some(Shape::Reference(_, _, referent)) = shape {
            shape = terms.shape(&checker.typed.types, terms.find_root(referent));
        }
        Ok(matches!(
            shape,
            Some(
                Shape::Primitive(_)
                    | Shape::Item(..)
                    | Shape::Aggregate(..)
                    | Shape::Array(..)
                    | Shape::DependentArray(..)
                    | Shape::Slice(_)
            )
        ))
    }

    pub(super) fn preview_inferred_result(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (source, nesting): (Site, u32),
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
        let before = terms.find_root(result);
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let preview = TraitProof::default().preview_associated_parameters(
            (checker, source, terms),
            assumptions,
            owner,
            &applied.lifetimes,
            &applied.arguments,
        );
        // Retain a usable shape or numeric constraint. Completion still checks the selected
        // parent's premises and publishes their region requirements. A conditional shape may
        // also be another, older inference variable: `B` in `impl<B, P: Out<Value = B>>`
        // becomes the caller's `?T` through `<(?T,) as Out>::Value`.
        let after = terms.find_root(result);
        let linked = conditional_shape && after != before && checkpoint.predates(after);
        let retain = matches!(preview, Ok(Some(complete)) if complete || conditional_shape)
            && (linked || has_previewable_result(&checker.typed.types, terms, result));
        // A callback input can sit under its signature's binder. Only keep
        // a preview there if its result can cross that binder unchanged.
        let bound = if retain && nesting != 0 {
            terms.has_free_bound_regions(&checker.typed.types, result)
        } else {
            Ok(false)
        };
        let retain = retain && matches!(bound, Ok(false));
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        bound.map_err(|failure| checker.error(source, failure.message()))?;
        preview.map(|_| ())
    }

    pub(super) fn instantiate_result(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, nesting): (Site, u32),
        selected: &SelectedImpl,
        template: TypeId,
        assumptions: Option<&Assumptions>,
    ) -> Result<Term> {
        let applied = &selected.applied;
        let owner = selected.owner;
        let result = super::substitute_type(
            checker,
            source,
            terms,
            template,
            Some(owner),
            &applied.lifetimes,
            &applied.arguments,
        )?;
        if let Some(ty) = result.concrete()
            && checker.typed.types.contains_projection(ty)
        {
            let mut roots = [ty];
            if let Some(assumptions) = assumptions {
                assumptions.normalize_equations(checker, source, &mut roots, nesting)?;
            }
            if let Some(result) = checker.closed_projection_result(roots[0]) {
                return Ok(result.into());
            }
            // A local parent can select a result containing an independent
            // closed projection. Prove and fold it before passing the shape
            // to body coercions or to the storage consumer.
            checker.normalize_closed_result_graph(
                source,
                &mut roots,
                None,
                super::MISSING_VALIDATED_IMPLEMENTATION,
            )?;
            return Ok(roots[0].into());
        }
        // A wrapper's output can name an impl parameter determined
        // solely by a nullary callback. With inputs, their projections
        // may also constrain the output lifetime. Leave those applications
        // to the full proof in the caller's scope.
        if checker.for_lowir
            && matches!(checker.typed.types.get(template), Shape::Parameter(..))
            && terms.variable_class(terms.find_root(result)) == Some(Class::Any)
            && let Some(assumptions) = assumptions
            && Self::nullary_callback_output(checker, terms, selected, template)
        {
            Self::preview_inferred_result(
                checker,
                terms,
                assumptions,
                (source, nesting),
                (owner, &selected.applied),
                (result, true),
            )?;
        }
        Ok(result)
    }

    // Only preview the dependency F: FnOnce() -> R when that one
    // premise determines the result. Another closure on the wrapper
    // must not trigger early deduction through unrelated premises.
    fn nullary_callback_output(
        checker: &Checker<'_>,
        terms: &Terms,
        selected: &SelectedImpl,
        template: TypeId,
    ) -> bool {
        let owner = selected.owner;
        let types = &checker.typed.types;
        let Some(&[index]) = checker
            .typed
            .traits
            .inferred_impl_parameters
            .as_ref()
            .and_then(|plans| plans.get(&owner))
            .map(AsRef::as_ref)
        else {
            return false;
        };
        // Hosted Fn bounds are stored as an equality for FnOnce::Output.
        // The direct profile retains the function signature on the trait.
        let subject = match checker.owner_predicates(owner)[index as usize].1 {
            Predicate::Trait(callback)
                if checker.graph.call_trait(callback.definition).is_some() =>
            {
                callback.subject
            }
            Predicate::ProjectionEq(left, right) if right == template => {
                use crate::names::source_bindings::Role;
                let Shape::Projection(member, subject, ..) = types.get(left) else {
                    return false;
                };
                if checker.graph.role(Role::FnOnceOutput) != Some(member) {
                    return false;
                }
                subject
            }
            _ => return false,
        };
        let Shape::Parameter(formal, _) = types.get(subject) else {
            return false;
        };
        let Some(Argument::Type(ty)) =
            checker
                .generics
                .argument(owner, &selected.applied.arguments, formal)
        else {
            return false;
        };
        let Some(Shape::Closure(_, signature, ..)) = terms.shape(types, terms.find_root(ty)) else {
            return false;
        };
        let signature = terms.find_root(signature);
        matches!(terms.shape(types, signature),
            Some(Shape::Function { binders: 0, parameters, .. })
            if terms.list_len(types, signature, parameters) == 0)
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
        // An adapter can spell its item as F::Output when its impl
        // already equates that exact application to R. Share R with
        // the caller while F's result is still open. The pending
        // projection still checks the callback and the full impl.
        if let Shape::Projection(member, ..) = checker.typed.types.get(template)
            && checker.graph.callable_output_member() == Some(member)
            && let Some(parameter) = checker.owner_predicates(selected.owner).iter().find_map(
                |&(_, clause)| match clause {
                    Predicate::ProjectionEq(left, right)
                        if left == template
                            && matches!(checker.typed.types.get(right), Shape::Parameter(..)) =>
                    {
                        Some(right)
                    }
                    _ => None,
                },
            )
        {
            return Self::instantiate_result(
                checker,
                terms,
                (source, nesting),
                selected,
                parameter,
                assumptions,
            )
            .map(Some);
        }
        // A directly selected adapter can also forward U::Item.
        // Infer the receiver before collecting the input terms the
        // projected result may reuse. The parent proof is still due.
        if let Some(assumptions) = assumptions
            && let Shape::Projection(_, subject, ..) = checker.typed.types.get(template)
            && let Shape::Parameter(formal, _) = checker.typed.types.get(subject)
            && let Some(Argument::Type(target)) =
                checker
                    .generics
                    .argument(selected.owner, &selected.applied.arguments, formal)
            && terms.variable_class(terms.find_root(target)) == Some(Class::Any)
        {
            Self::preview_inferred_result(
                checker,
                terms,
                assumptions,
                (source, nesting),
                (selected.owner, &selected.applied),
                (target, false),
            )?;
        }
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
        // Projections with an unknown Self waiting behind the others since
        // the last one made progress.
        let mut forwarded = None;
        let mut waiting = 0;
        let mut visited = HashSet::default();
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
            let direct = forwarded.take() == Some(projection.result);
            let previous = projections.len();
            let types = &checker.typed.types;
            let root = terms.find_root(goal.subject);
            let subject = terms.shape(types, root);
            if assumptions
                .is_some_and(|assumptions| assumptions.has_quantified_trait(goal.definition))
            {
                return Ok(false);
            }
            let caller_candidate = assumptions.is_some_and(|assumptions| {
                assumptions.matching(goal.definition).iter().any(|premise| {
                    // A previous call can add a different opaque producer's
                    // public bound to this body. Distinct opaque identities
                    // cannot match, even with inference variables in both.
                    if let (Some(Shape::Opaque(a, ..)), Shape::Opaque(b, ..)) =
                        (subject, types.get(premise.subject))
                        && a != b
                    {
                        return false;
                    }
                    // A rigid caller receiver cannot match a reference
                    // or nominal adapter even with open arguments. A
                    // projection is rigid unless an equation gives its
                    // normal form, as for a projected local's contract.
                    !matches!(subject, Some(Shape::Aggregate(..) | Shape::Reference(..)))
                        || match types.get(premise.subject) {
                            // A method lookup can install an object's own
                            // contract in this body. It cannot be the same
                            // receiver as a nominal adapter or a reference.
                            Shape::Opaque(..) | Shape::Parameter(..) | Shape::Object(..) => false,
                            Shape::Projection(..) => assumptions
                                .equation_result(types, premise.subject)
                                .is_some(),
                            _ => true,
                        }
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
            } else if let Some(object_result) = Self::deferred_object_associated_result(
                &checker.typed.types,
                terms,
                projection.member,
                &goal,
            ) {
                object_result
            } else if nesting == 0
                && let Some(public) = Self::public_result_shape(
                    checker,
                    terms,
                    (source, projection.member),
                    &goal,
                    &mut projections,
                )?
            {
                // A public equality forwarding exactly one projection
                // shares its result with the enclosing operand. Carry
                // that identity through the next step only.
                if let [child] = &projections[previous..]
                    && child.result == public
                {
                    forwarded = Some(public);
                }
                public
            } else if let Some(output) =
                checker.authored_resumable_output(terms, projection.member, &goal)
            {
                // A forwarded projection can reuse the frame's open result term.
                output
            } else if caller_candidate {
                return Ok(false);
            } else if subject.is_none() && terms.variable_class(root) == Some(Class::Any) {
                // As in rustc, an unknown Self selects no implementation: every
                // header would match it. Let the other projections, which may
                // fix it, go first, and stop once only such projections remain.
                if waiting == projections.len() {
                    return Ok(false);
                }
                waiting += 1;
                projections.insert(
                    0,
                    DeferredProjection {
                        arguments: goal.arguments,
                        ..projection
                    },
                );
                continue;
            } else {
                if !visited.insert((projection.member, root)) {
                    return Ok(false);
                }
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
                        // One tuple element can depend on a lifetime
                        // inferred from an associated equality, as in
                        // Copied<I> where I::Item is a reference. Match
                        // under the caller's premises before defaulting
                        // an unrelated numeric input of the same tuple.
                        assumptions,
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
            waiting = 0;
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
                // When the member forwards U::Item and a premise
                // determines U, keep the inferred receiver so the next
                // projection can use it before numeric fallback.
                let target = match &projections[previous..] {
                    [child]
                        if child.result == part
                            && terms.variable_class(terms.find_root(child.subject))
                                == Some(Class::Any) =>
                    {
                        child.subject
                    }
                    _ => part,
                };
                Self::preview_inferred_result(
                    checker,
                    terms,
                    assumptions,
                    (source, 0),
                    (owner, &matched),
                    (target, true),
                )?;
                if direct {
                    TraitProof::infer_forwarded_results(
                        (checker, source, terms),
                        assumptions,
                        (owner, &matched.lifetimes, &matched.arguments),
                    )?;
                }
            }
        }
        Ok(false)
    }

    /// Reads a unique associated-type equality directly from a deferred trait
    /// object's bounds while its bound arguments still contain open inference
    /// variables.
    pub(super) fn deferred_object_associated_result(
        types: &Types,
        terms: &Terms,
        member: DefId,
        goal: &Goal,
    ) -> Option<Term> {
        if goal.lifetimes != List::EMPTY || !goal.arguments.is_empty() {
            return None;
        }
        let subject = terms.find_root(goal.subject);
        if !terms.is_deferred_object(subject) {
            return None;
        }
        let bounds = terms.object_bound_terms(types, subject)?;
        let mut found = None;
        for (bound, arguments) in bounds {
            let store::ObjectBound::Equality(bound_member, inputs, result) = bound else {
                continue;
            };
            if bound_member == member
                && inputs.binders == 0
                && inputs.lifetimes == List::EMPTY
                && arguments.is_empty()
                && found.replace(result).is_some_and(|prev| prev != result)
            {
                return None;
            }
        }
        found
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
        let shape = application.projection(member);
        let lookup = |assumptions: &Assumptions, types: &Types| {
            types
                .find_shape(shape)
                .and_then(|ty| assumptions.equation_result(types, ty))
        };
        let projected = matches!(
            checker.typed.types.get(application.subject),
            Shape::Projection(..)
        );
        let result = if assumptions.contains(application) {
            lookup(assumptions, &checker.typed.types)
        } else if projected {
            // A projected receiver can have an exact declared result contract
            // even if the caller did not spell that receiver's own bounds.
            assumptions
                .projection_result_facts(checker, source, application.subject)?
                .filter(|facts| {
                    facts.contains(application) && !facts.has_quantified_trait(goal.definition)
                })
                .and_then(|facts| lookup(&facts, &checker.typed.types))
        } else {
            None
        };
        if result.is_none() && projected {
            return Self::proven_receiver_result(checker, (source, nesting), assumptions, shape);
        }
        // A contract's equation can name another projection of the caller,
        // as `Iter<Item = Self::Item>` does. Its own equation completes it.
        let Some(result) = result else {
            return Ok(None);
        };
        let mut roots = [result];
        assumptions.normalize_equations(checker, source, &mut roots, nesting)?;
        Ok(Some(roots[0]))
    }

    // A projected receiver's parent can follow from that receiver's own
    // contract or from a family's declared bounds rather than a premise.
    // The completed request normalizes its fully known application with
    // those proofs; the shape preview uses the same normal form. A scratch
    // proof keeps its obligations out of the request, which still owns
    // them, so only a result without lifetimes is a usable shape.
    fn proven_receiver_result(
        checker: &mut Checker<'_>,
        (source, nesting): (Site, u32),
        assumptions: &Assumptions,
        shape: Shape<TypeId>,
    ) -> Result<Option<TypeId>> {
        let original = checker.typed.types.intern(shape);
        let mut proof = TraitProof::default();
        let result = proof.under_binders(nesting, |proof| {
            proof.normalize_required_type(
                checker,
                source,
                assumptions,
                original,
                (NonZeroU32::MIN, None, nesting),
            )
        })?;
        Ok((result != original && !checker.typed.types.has_regions(result)).then_some(result))
    }
}
