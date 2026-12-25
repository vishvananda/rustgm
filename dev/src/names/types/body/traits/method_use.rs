use super::{
    Argument, Body, Class, ConstArgument, DefId, Goal, GoalOrigin, Missing, NodeLink, Outcome,
    PendingProjection, ProjectedResult, RegionOrigin, Result, Shape, Site, Term, Value, store,
};

impl Body<'_, '_> {
    // An adapter that stores the type of its callback's borrowed input
    // can have no operands at all. Infer that type from the function
    // item, leaving its independent lifetime in the caller's frame.
    pub(in crate::names::types::body) fn infer_adapter_receiver(
        &mut self,
        site: Site,
        result: Term,
    ) -> Result<()> {
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let Some((source, goal)) = self.scratch.trait_work.pending.last() else {
            return Ok(());
        };
        let result = terms.find_root(result);
        if *source != site || result.concrete().is_some() || goal.arguments.is_empty() {
            return Ok(());
        }
        let Some(Shape::Item(_, signature, ..)) = terms.shape(types, terms.find_root(goal.subject))
        else {
            return Ok(());
        };
        let Some(Shape::Function { binders: 2.., .. }) =
            terms.shape(types, terms.find_root(signature))
        else {
            return Ok(());
        };
        let Some(Shape::Aggregate(_, _, _, list)) = terms.shape(types, result) else {
            return Ok(());
        };
        let inputs = terms.item_arguments(types, result, list);
        let input_roots = (inputs.len() > 8).then(|| {
            inputs
                .iter()
                .filter_map(|&arg| match arg {
                    Argument::Type(ty) => Some(terms.find_root(ty)),
                    Argument::Const(_) => None,
                })
                .collect::<crate::fasthash::HashSet<_>>()
        });
        let pending: Vec<_> = goal
            .arguments
            .iter()
            .filter_map(|&argument| {
                let Argument::Type(input) = argument else {
                    return None;
                };
                let input = terms.find_root(input);
                let mentioned = match &input_roots {
                    Some(roots) => roots.contains(&input),
                    None => inputs.iter().any(
                        |&arg| matches!(arg, Argument::Type(t) if terms.find_root(t) == input),
                    ),
                };
                (terms.variable_class(input) == Some(Class::Any) && mentioned).then_some(input)
            })
            .collect();
        for input in pending {
            self.advance_borrowed_dispatch(site, input, true, None)?;
        }
        Ok(())
    }

    // A function item used as a receiver can take a borrowed argument
    // or supply one to the closure of a chained adapter. Keep any
    // named caller lifetime outside the function's own binder.
    pub(in crate::names::types::body) fn advance_borrowed_dispatch(
        &mut self,
        site: Site,
        input: Term,
        mutable: bool,
        region: Option<super::Region>,
    ) -> Result<()> {
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let input = terms.find_root(input);
        let mut matched_higher = false;
        let mut has_multi_binder = false;
        let pending_before = self.scratch.trait_work.pending.len();
        for (_, goal) in &self.scratch.trait_work.pending {
            if !super::dispatch_takes(terms, goal, input) {
                continue;
            }
            let subject = terms.find_root(goal.subject);
            let signature = match terms.shape(types, subject) {
                Some(Shape::Item(_, sig, ..)) => terms.find_root(sig),
                _ => subject,
            };
            if let Some(Shape::Function { binders: 1.., .. }) = terms.shape(types, signature) {
                matched_higher = true;
                if matches!(terms.shape(types, subject), Some(Shape::Item(..)))
                    && matches!(
                        terms.shape(types, signature),
                        Some(Shape::Function { binders: 2.., .. })
                    )
                {
                    has_multi_binder = true;
                }
            }
        }
        if !matched_higher {
            return Ok(());
        }
        let region = match region {
            None | Some(super::Region::Bound { .. }) => {
                // A factory may return the adapter before the caller
                // chooses the lifetime of this callback argument.
                let origin = if self.scratch.closure_body && self.checker.for_lowir {
                    RegionOrigin::ResultArgument
                } else {
                    RegionOrigin::Inference
                };
                self.region_var(site, origin)
            }
            Some(region) => region,
        };
        self.scratch.terms.dispatch_borrow = Some((input, mutable, region));
        let result = self.advance_dispatch_input(input);
        self.scratch.terms.dispatch_borrow = None;
        result?;
        if self.shape(input).1.is_none()
            && self.scratch.terms.variable_class(input) == Some(Class::Any)
            && (has_multi_binder || self.scratch.trait_work.pending.len() != pending_before)
        {
            let terms = &self.scratch.terms;
            let types = &self.checker.typed.types;
            let mut siblings = Vec::new();
            let mut seen = crate::fasthash::HashSet::default();
            for (_, goal) in &self.scratch.trait_work.pending {
                if !super::dispatch_takes(terms, goal, input) {
                    continue;
                }
                let subject = terms.find_root(goal.subject);
                let Some(Shape::Item(_, signature, ..)) = terms.shape(types, subject) else {
                    continue;
                };
                if !matches!(
                    terms.shape(types, terms.find_root(signature)),
                    Some(Shape::Function { binders: 2.., .. })
                ) {
                    continue;
                }
                for &argument in &goal.arguments {
                    let Argument::Type(other) = argument else {
                        continue;
                    };
                    let other = terms.find_root(other);
                    if other != input
                        && terms.variable_class(other) == Some(Class::Any)
                        && seen.insert(other)
                    {
                        siblings.push(other);
                    }
                }
            }
            for other in siblings {
                if self.shape(input).1.is_some() {
                    break;
                }
                let origin = if self.scratch.closure_body && self.checker.for_lowir {
                    RegionOrigin::ResultArgument
                } else {
                    RegionOrigin::Inference
                };
                let sibling_region = self.region_var(site, origin);
                self.scratch.terms.dispatch_borrow = Some((other, mutable, sibling_region));
                let step = self.advance_dispatch_input(other);
                self.scratch.terms.dispatch_borrow = None;
                step?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn trait_declaration_item(
        &mut self,
        site: Site,
        declaration: DefId,
        goal: Goal,
        source: Option<(Option<Site>, bool)>,
        context: (bool, Option<Term>),
        receiver: Option<&mut super::super::methods::SelectedReceiver>,
    ) -> Result<Value> {
        self.trait_declaration_use(
            (site, true, true),
            declaration,
            goal,
            source,
            context,
            receiver,
        )
    }

    pub(in crate::names::types::body) fn trait_declaration_use(
        &mut self,
        (site, retain_binding, written): (Site, bool, bool),
        declaration: DefId,
        mut goal: Goal,
        source: Option<(Option<Site>, bool)>,
        (bound, result_hint): (bool, Option<Term>),
        mut receiver: Option<&mut super::super::methods::SelectedReceiver>,
    ) -> Result<Value> {
        use crate::names::source_bindings::Role;

        if let Some(subject) = self.scratch.terms.root(goal.subject).concrete()
            && matches!(self.checker.typed.types.get(subject), Shape::Object(..))
            && self
                .checker
                .typed
                .traits
                .object_methods(goal.definition)
                .contains(&declaration)
        {
            self.prepare_object_contract(subject);
        }
        if self.checker.listing.semantics
            && self.direct_callee == Some(site)
            && source.is_some_and(|(written, _)| written.is_some())
            && self.scratch.trait_work.universal_count != 0
            && self
                .method_receiver_shape(declaration)
                .is_some_and(|(_, depth)| depth == 0)
        {
            goal.subject = self.open_written_reference_self(site, goal.subject);
        }
        if self.checker.listing.semantics || self.checker.for_lowir {
            // Retain the region selected for inferred Self separately from
            // the operand's region and the implementation's witness.
            self.scratch.terms.mark_generic_argument(goal.subject);
        }
        let mut arguments = Vec::with_capacity(1 + goal.arguments.len());
        arguments.push(Argument::Type(goal.subject));
        arguments.extend_from_slice(&goal.arguments);
        let prior = (!retain_binding)
            .then(|| self.checker.references.get(&site).copied())
            .flatten();
        if written {
            arguments.extend(self.method_value_arguments(site, declaration)?);
        }
        if retain_binding {
            self.checker.references.insert(site, declaration);
            if self.checker.requests.bodies {
                self.checker
                    .typed
                    .links
                    .push((site, NodeLink::Binding(declaration)));
            }
        }
        let caller_result = source.is_some_and(|(subject, explicit)| explicit && subject.is_some())
            && self.direct_projected_result(site, declaration)
            && goal.subject.concrete().is_some_and(|ty| {
                goal.lifetimes != store::List::EMPTY || self.checker.typed.types.has_regions(ty)
            })
            && goal.arguments.iter().all(|argument| match argument {
                Argument::Type(ty) => ty.concrete().is_some(),
                Argument::Const(value) => !matches!(value, ConstArgument::Infer(_)),
            });

        let open_projection = match self.shape(goal.subject) {
            (term, Some(shape)) if term.concrete().is_none() => match shape {
                Shape::Future(..) => [Role::IntoFutureIntoFuture, Role::FuturePoll]
                    .into_iter()
                    .any(|role| self.checker.graph.role(role) == Some(declaration)),
                Shape::Aggregate(..) | Shape::Reference(..)
                    if self.checker.graph.role(Role::IntoIterIntoIter) == Some(declaration) =>
                {
                    match shape {
                        Shape::Reference(_, _, referent) => matches!(
                            self.shape(referent).1,
                            Some(Shape::Array(..) | Shape::DependentArray(..)),
                        ),
                        _ => true,
                    }
                }
                _ => false,
            },
            _ => false,
        };
        let projected = self
            .checker
            .typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.method(declaration))
            // Local projection selection can expose a generated shape
            // before dispatch settles every argument of its receiver.
            .filter(|_| !caller_result && !open_projection);
        if let Some(declaration) = projected {
            let results = self
                .scratch
                .trait_work
                .projected_results
                .get_or_insert_with(Box::default);
            results.pending.insert(
                site,
                PendingProjection {
                    trait_definition: goal.definition,
                    result: ProjectedResult {
                        declaration,
                        callable: self.scratch.terms.variable(Class::Any),
                        invocation: self.scratch.terms.variable(Class::Any),
                    },
                    stored: None,
                },
            );
        }
        let captures = self
            .checker
            .typed
            .types
            .region_lists
            .get(goal.lifetimes)
            .to_vec();
        let mut checked_dispatch = false;
        if let Some(receiver) = receiver.as_deref_mut()
            && receiver.borrows_reference_self()
        {
            goal.origin = Some(GoalOrigin::Dispatch {
                scoped_result: false,
            });
            checked_dispatch = self.prepare_reference_self_dispatch(site, &goal, receiver)?;
        }
        let opaque_body_call = receiver.as_ref().is_some_and(|r| {
            r.inspection == super::super::methods::ReceiverInspection::OpaqueBodyCall
        });
        let deferred = bound
            && source.is_none()
            && (!captures.is_empty()
                || opaque_body_call
                || receiver.as_ref().is_some_and(|r| {
                    matches!(
                        r.inspection,
                        super::super::methods::ReceiverInspection::OpaqueProducer
                            | super::super::methods::ReceiverInspection::OpaqueLookup
                    )
                }));
        if bound && self.checker.inspect_generics && self.direct_callee == Some(site) {
            self.prepare_forwarded_family_call(site, declaration, &goal)?;
        }
        let owned = if !bound
            && !checked_dispatch
            && source.is_none()
            && receiver
                .as_ref()
                .is_some_and(|receiver| receiver.borrow.is_none())
        {
            self.stage_owned_opaque_receiver(site, declaration, &mut goal)?
        } else {
            None
        };
        let (callable, scoped_result) = if let Some(receiver) = receiver
            .as_deref_mut()
            .filter(|receiver| receiver.inspection.quantified())
        {
            self.specialize_quantified_bound_receiver(
                site,
                declaration,
                &mut arguments,
                &captures,
                (receiver, &goal),
            )?
        } else {
            let item = self.specialize_associated_capture(
                site,
                declaration,
                &mut arguments,
                &captures,
                (deferred, result_hint, false),
            );
            if !retain_binding {
                if let Some(prior) = prior {
                    self.checker.references.insert(site, prior);
                } else {
                    self.checker.references.remove(&site);
                }
            }
            (item?, false)
        };
        if opaque_body_call {
            // The selected caller premise supplies the only generic input.
            // Its method has no further conditions to check at body finish.
            debug_assert_eq!(self.scratch.generic_items.last(), Some(&(site, callable)));
            self.scratch.generic_items.pop();
        }
        if let Some(owned) = owned {
            self.finish_owned_opaque_receiver(
                site,
                callable,
                owned,
                receiver.ok_or(Missing("receiver"))?,
            )?;
            checked_dispatch = true;
        }
        if self.scratch.trait_work.has_universal_aliases()
            && self.checker.has_projected_signature(declaration)
        {
            let Argument::Type(subject) = arguments[0] else {
                unreachable!();
            };
            goal.subject = subject;
            let end = 1 + goal.arguments.len();
            goal.arguments.copy_from_slice(&arguments[1..end]);
        }
        self.retain_trait_use(
            site,
            declaration,
            &goal,
            source,
            (callable, bound, retain_binding),
        );
        if !checked_dispatch && (!bound || goal.assumption_only || projected.is_some()) {
            let caller_lifetimes = self.checker.inspect_traits
                && source.is_some_and(|(subject, explicit)| explicit && subject.is_some())
                && self.checker.has_projected_signature(declaration)
                && captures
                    .iter()
                    .any(|&region| self.scratch.trait_work.is_universal_alias(region));
            if caller_lifetimes
                || self.projected_path_has_type_captures(site, declaration, &arguments)
            {
                // Queue the projections' callable premises in the caller's
                // scope before opening the selected impl's dispatch scope.
                self.collect_callable_traits()?;
            }
            goal.origin = Some(GoalOrigin::Dispatch { scoped_result });
            self.scratch.trait_work.pending.push((site, goal));
        } else if bound
            && !checked_dispatch
            && self.checker.inspect_generics
            && self.has_trait_opaque_result(declaration)
        {
            // Lookup already found the complete caller premise, with no
            // generic inputs or witnesses left to open for dispatch.
            self.retain_dispatch_proof(site, self.dispatch_proof_position()?)?;
            self.retain_bound_opaque_callable(site, callable)?;
        }
        Ok(Value::new(callable))
    }

    fn retain_trait_use(
        &mut self,
        site: Site,
        declaration: DefId,
        goal: &Goal,
        source: Option<(Option<Site>, bool)>,
        (callable, bound, retain_binding): (Term, bool, bool),
    ) {
        if !self.checker.listing.semantics {
            return;
        }
        if bound {
            self.scratch
                .trait_work
                .bound_items
                .get_or_insert_with(Box::default)
                .insert(callable);
            if source.is_some() && self.direct_callee != Some(site) {
                self.retain_universal_aliases(site);
            }
        }
        let traits = &mut self.checker.typed.traits;
        if let Some((written, explicit)) = source {
            traits
                .paths
                .push((site, declaration, goal.definition, written, explicit, bound));
        } else if retain_binding {
            let opaque = self.checker.inspect_generics
                && self
                    .scratch
                    .terms
                    .root(goal.subject)
                    .concrete()
                    .is_some_and(|ty| {
                        matches!(self.checker.typed.types.get(ty), Shape::Opaque(..))
                    });
            traits
                .dot_methods
                .insert(site, (declaration, bound && !opaque));
        }
    }

    pub(super) fn prepare_projected_dispatch(
        &mut self,
        site: Site,
        goal: &Goal,
    ) -> Result<Option<ProjectedResult>> {
        if !matches!(goal.origin, Some(GoalOrigin::Dispatch { .. })) {
            return Ok(None);
        }
        let projected = self
            .scratch
            .trait_work
            .projected_results
            .as_ref()
            .and_then(|results| results.pending.get(&site))
            .filter(|pending| pending.trait_definition == goal.definition)
            .map(|pending| pending.result);
        if projected.is_some()
            && let Some(subject) = self.scratch.terms.root(goal.subject).concrete()
        {
            // Dispatch and its result normalization consume the same
            // published premises, including when an operand inferred Self.
            self.prepare_opaque_contract(site, subject)?;
        }
        Ok(projected)
    }

    // A dispatch that stalled on an inferred trait argument may still
    // have a known result from the call's context. Match the associated
    // definition only for a unique candidate. The caller must then prove
    // the dispatch and check its result normally, including all premises.
    pub(super) fn infer_projected_method_input(
        &mut self,
        site: Site,
        goal: &Goal,
        result: ProjectedResult,
    ) -> Result<bool> {
        let work = &self.scratch.trait_work;
        let terms = &mut self.scratch.terms;
        if goal.assumption_only
            || terms.find_root(goal.subject).concrete().is_none()
            || !goal.arguments.iter().any(|argument| {
                matches!(argument, Argument::Type(ty) if terms.find_root(*ty).concrete().is_none())
            })
            || !work.assumptions.matching(goal.definition).is_empty()
            || work.assumptions.has_quantified_trait(goal.definition)
        {
            return Ok(false);
        }
        let Some(expected) = terms
            .finish_known(&mut self.checker.typed.types, result.invocation)
            .map_err(|failure| self.checker.error(site, failure.message()))?
            .filter(|&ty| !self.checker.typed.types.contains_projection(ty))
        else {
            return Ok(false);
        };
        self.scratch.local_projections.infer_projected_output(
            self.checker,
            terms,
            &work.assumptions,
            site,
            goal,
            (result.declaration, store::List::EMPTY, expected),
        )
    }

    fn prepare_reference_self_dispatch(
        &mut self,
        site: Site,
        goal: &Goal,
        receiver: &mut super::super::methods::SelectedReceiver,
    ) -> Result<bool> {
        let (subject, Some(Shape::Reference(mutable, _, referent))) = self.shape(goal.subject)
        else {
            unreachable!();
        };
        if subject.concrete().is_none() {
            return Ok(false);
        }
        let invocation = self.region_var(site, RegionOrigin::CallArgument);
        let borrow = self.region_var(site, RegionOrigin::ExpressionBorrow);
        let outer = Shape::Reference(
            receiver.borrow.ok_or(Missing("borrow information"))?,
            borrow,
            subject,
        );
        receiver.borrow_term = Some(self.scratch.terms.defer_structure(outer, &[]));
        receiver.open_reference_self(invocation);
        // Opening the outer receiver also establishes that its projected
        // reference is well formed for the invocation. The impl still
        // witnesses the original inner lifetime of Self.
        let projected = self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Reference(mutable, invocation, referent),
            &[],
        );
        self.scratch.inferred_well_formed.push((site, projected));
        let proven = matches!(self.prove_body_trait(site, goal)?, Outcome::Proven(_));
        if receiver.borrow == Some(true) && receiver.dereferences != 0 {
            self.finish_local_input_borrows()?;
        }
        if receiver.dereferences == 0 {
            self.retain_receiver_shape(
                subject,
                receiver.borrow.ok_or(Missing("borrow information"))?,
            );
        }
        Ok(proven)
    }
}
