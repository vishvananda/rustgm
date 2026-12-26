use super::{
    Body, Capability, CapabilityCause, Class, DefId, Missing, NodeLink, Predicate, Region,
    RegionOrigin, Relation, Result, Shape, Site, Term, TypeId, UNIT, declarations, store,
};
use crate::names::types::declarations::generics::Argument;
use crate::names::types::declarations::traits::{
    Application, Assumptions, Goal, Outcome, UNSATISFIED,
};
use crate::names::types::regions::{quantified::Clause, substitute};
use crate::names::types::store::{List, ObjectBound, ObjectInputs};

pub(super) struct OpenConversion {
    source: Site,
    lifetime_site: Site,
    concrete: Term,
    object: Term,
    shared: bool,
}

impl Body<'_, '_> {
    pub(super) fn finish_object_conversions(&mut self) -> Result<()> {
        let Some(mut conversions) = self.scratch.object_conversions.take() else {
            return Ok(());
        };
        for conversion in conversions.drain(..) {
            self.infer_object_results(conversion.source, conversion.concrete, conversion.object)?;
            let concrete = self.finish_term(conversion.concrete)?;
            let object = self.finish_term(conversion.object)?;
            self.relate_object_storage_at(
                conversion.source,
                conversion.lifetime_site,
                concrete.into(),
                object,
                conversion.shared,
            )?;
        }
        self.scratch.object_conversions.restore(conversions);
        Ok(())
    }

    pub(super) fn defer_object_conversion(
        &mut self,
        source: Site,
        concrete: Term,
        object: Term,
        shared: bool,
    ) {
        let lifetime_site = self.reborrow_source(source);
        self.scratch
            .object_conversions
            .ensure()
            .push(OpenConversion {
                source,
                lifetime_site,
                concrete,
                object,
                shared,
            });
    }

    pub(super) fn object_closure_hint(&mut self, site: Site, object: Term) -> Result<Option<Term>> {
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let Some(bounds) = terms.object_bound_terms(types, object) else {
            return Ok(None);
        };
        let mut signature = None;
        for (bound, arguments) in bounds {
            let (ObjectBound::Principal(def, inputs) | ObjectBound::Supertrait(def, inputs)) =
                bound
            else {
                continue;
            };
            if self.checker.graph.call_trait(def).is_none() || inputs.binders != 0 {
                continue;
            }
            let &[Argument::Type(candidate)] = arguments else {
                unreachable!()
            };
            if signature
                .replace(candidate)
                .is_some_and(|previous| previous != candidate)
            {
                return Ok(None);
            }
        }
        match signature {
            Some(signature) => self
                .normalize_callable_type(site, signature, false)
                .map(Some),
            None => self.source_object_closure_hint(site, object),
        }
    }

    fn source_object_closure_hint(&mut self, site: Site, object: Term) -> Result<Option<Term>> {
        let Some(output) = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::FnOnceOutput)
        else {
            return Ok(None);
        };
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let mut signature = None;
        for (bound, arguments) in terms
            .object_bound_terms(types, object)
            .ok_or(Missing("object bounds"))?
        {
            let ObjectBound::Equality(member, inputs, result) = bound else {
                continue;
            };
            if member != output {
                continue;
            }
            let &[Argument::Type(tuple)] = arguments else {
                continue;
            };
            let tuple = terms.find_root(tuple);
            let Some(Shape::Tuple(parameters)) = terms.shape(types, tuple) else {
                continue;
            };
            let callable = (inputs.binders, tuple, parameters, terms.find_root(result));
            if signature
                .replace(callable)
                .is_some_and(|previous| previous != callable)
            {
                return Ok(None);
            }
        }
        let Some((binders, tuple, parameters, result)) = signature else {
            return Ok(None);
        };
        let shape = Shape::Function {
            binders,
            parameters,
            result,
            unsafe_: false,
            abi: store::Abi::Rust,
            variadic: false,
        };
        let shift_outer = |region, depth| match region {
            Region::Bound { depth: owner, .. } if owner >= depth => substitute::shift(region, 1),
            _ => region,
        };
        if tuple.concrete().is_none() || result.concrete().is_none() {
            // The callable inputs are available before the object's result
            // type is inferred. Keep that result in the caller's terms.
            let children: Vec<_> = (0..terms.list_len(types, tuple, parameters))
                .map(|index| terms.list_child(types, tuple, parameters, index))
                .collect();
            let mut signature =
                self.scratch
                    .terms
                    .structure(&mut self.checker.typed.types, shape, &children);
            if binders == 0 {
                signature = self
                    .map_deferred_closure_signature(site, signature, 0, &|region, depth| {
                        Some(shift_outer(region, depth))
                    })?
                    .0;
            }
            return self.normalize_callable_context(site, signature).map(Some);
        }
        let shape = shape.try_map(Term::resolved_type, Ok)?;
        let types = &mut self.checker.typed.types;
        let Shape::Function {
            binders,
            parameters,
            result,
            ..
        } = shape
        else {
            unreachable!()
        };
        let signature = if binders == 0
            && (types.has_regions(result)
                || types
                    .lists
                    .get(parameters)
                    .iter()
                    .any(|&ty| types.has_regions(ty)))
        {
            // Unquantified object clauses use regions in the enclosing scope.
            self.scratch.substitutions.map_signature(
                types,
                shape,
                0,
                &shift_outer,
                substitute::SignatureOrder::Inputs,
            )
        } else {
            types.intern(shape)
        };
        self.normalize_callable_type(site, signature.into(), false)
            .map(Some)
    }

    pub(super) fn outlives_argument_source(&mut self, site: Site, ty: TypeId) -> Site {
        if !self.checker.typed.types.has_object_types() {
            return site;
        }
        let inputs =
            self.scratch
                .trait_work
                .outlives_call_source(site, ty, &mut self.scratch.terms);
        if let Some(source) = inputs {
            return source;
        }
        if matches!(self.checker.typed.types.get(ty), Shape::Reference(..))
            && declarations::path_argument_sites(self.checker, site, false)
                .is_ok_and(|args| args.is_some())
        {
            return self.regions.root;
        }
        site
    }

    /// When forming an object, the pointee determines holes in the
    /// associated type equalities. A source object supplies the same
    /// information through its principal or inherited bindings. The
    /// conversion still has to prove the full destination contract.
    pub(super) fn infer_object_results(
        &mut self,
        site: Site,
        subject: Term,
        target: Term,
    ) -> Result<()> {
        if !self.scratch.terms.is_deferred_object(target) {
            return Ok(());
        }
        let subject = if let Some(subject) = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, subject)
            .map_err(|failure| self.checker.error(site, failure.message()))?
        {
            subject
        } else {
            self.infer_open_subject_object_results(site, subject, target)?;
            let Some(subject) = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, subject)
                .map_err(|failure| self.checker.error(site, failure.message()))?
            else {
                return Ok(());
            };
            subject
        };
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let Some(bounds) = terms.object_bound_terms(types, target) else {
            return Ok(());
        };
        let mut equations = Vec::new();
        let mut quantified_equations = Vec::new();
        let mut principal = None;
        let fn_output = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::FnOnceOutput);
        let async_output = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::AsyncFnOnceOutput);
        for (bound, arguments) in bounds {
            if let ObjectBound::Principal(definition, inputs) = bound
                && inputs.binders == 0
                && arguments.iter().any(|arg| matches!(arg, Argument::Type(t) if terms.variable_class(terms.find_root(*t)).is_some()))
            {
                principal = Some(Goal {
                    definition, subject: subject.into(), lifetimes: inputs.lifetimes,
                    arguments: arguments.to_vec(), assumption_only: false, origin: None,
                });
            }
            let ObjectBound::Equality(member, inputs, result) = bound else {
                continue;
            };
            if inputs.binders == 0
                && terms.find_root(result).concrete().is_none()
                && arguments.iter().all(|arg| match arg {
                    Argument::Type(ty) => ty.concrete().is_some(),
                    Argument::Const(value) => {
                        !matches!(value, declarations::generics::ConstArgument::Infer(_))
                    }
                })
            {
                equations.push((member, inputs.lifetimes, arguments.to_vec(), result));
            } else if inputs.binders != 0
                && terms.find_root(result).concrete().is_none()
                && (Some(member) == fn_output || Some(member) == async_output)
                && let &[Argument::Type(tuple)] = arguments
                && let Some(tuple) = terms.find_root(tuple).concrete()
            {
                quantified_equations.push((inputs.binders, tuple, result));
            }
        }
        // A unique implementation can fix the principal's open inputs
        // independently of any associated output equality.
        if let Some(goal) = principal {
            self.prove_body_trait(site, &goal)?;
        }
        for (member, lifetimes, arguments, expected) in equations {
            let types = &mut self.checker.typed.types;
            let arguments = types.arguments.intern(&arguments);
            let projection = types.intern(Shape::Projection(member, subject, lifetimes, arguments));
            let actual = self.normalize_required_type(site, projection)?;
            self.unify(expected, actual.into(), site)?;
        }
        if !quantified_equations.is_empty() {
            self.infer_quantified_object_callable_outputs(site, subject, quantified_equations)?;
        }
        Ok(())
    }

    /// Infer open object arguments from a pointee whose own type arguments or
    /// closure output are still open (for example, `Function<M, F, ?U>` coerced
    /// to `dyn Routine<?M, ?T>`, or a closure returning `Option<Poll<Res<(), ?U>>>`
    /// coerced to `dyn FnMut(&mut Context<'_>) -> Option<Poll<?T>>`).
    fn infer_open_subject_object_results(
        &mut self,
        site: Site,
        subject: Term,
        target: Term,
    ) -> Result<()> {
        let (subject, shape) = self.shape(subject);
        match shape {
            Some(Shape::Closure(_, signature, ..)) => {
                if let Some(expected) = self.object_closure_hint(site, target)?
                    && let Err(super::terms::Failure::Budget) = self
                        .relate_callable_operand((signature, expected), Relation::ClosureInference)
                {
                    return Err(self
                        .checker
                        .error(site, super::terms::Failure::Budget.message()));
                }
                return Ok(());
            }
            Some(Shape::Item(..) | Shape::Function { .. }) => {
                let signature = match shape {
                    Some(Shape::Item(_, signature, ..)) => signature,
                    _ => subject,
                };
                if let Some(expected) = self.object_closure_hint(site, target)?
                    && let Err(super::terms::Failure::Budget) = self.relate_callable_operand(
                        (signature, expected),
                        Relation::CallableInference { inputs_only: false },
                    )
                {
                    return Err(self
                        .checker
                        .error(site, super::terms::Failure::Budget.message()));
                }
                return Ok(());
            }
            Some(Shape::Aggregate(..)) => {}
            _ => return Ok(()),
        }
        let principal = {
            let types = &self.checker.typed.types;
            let terms = &self.scratch.terms;
            let Some(mut bounds) = terms.object_bound_terms(types, target) else {
                return Ok(());
            };
            bounds.find_map(|(bound, arguments)| {
                let ObjectBound::Principal(definition, inputs) = bound else {
                    return None;
                };
                (inputs.binders == 0).then(|| Goal {
                    definition,
                    subject,
                    lifetimes: inputs.lifetimes,
                    arguments: arguments.to_vec(),
                    assumption_only: false,
                    origin: None,
                })
            })
        };
        if let Some(goal) = principal {
            self.prove_body_trait(site, &goal)?;
        }
        Ok(())
    }

    /// Infer an open `FnOnce::Output` on a higher-ranked callable trait object
    /// from an unambiguous callable bound or concrete callable signature on
    /// `subject` (for example, coercing `C: FnMut(&str, &Entry<'_>) -> T` to
    /// `&mut dyn FnMut(&str, &Entry<'_>) -> ?T`).
    fn infer_quantified_object_callable_outputs(
        &mut self,
        site: Site,
        subject: TypeId,
        equations: Vec<(u32, TypeId, Term)>,
    ) -> Result<()> {
        self.prepare_trait_assumptions()?;
        let mut signatures = Vec::new();
        if let Some(candidates) = self.bound_call_signatures(site, subject)? {
            signatures.extend(candidates.signatures());
        } else {
            let direct = match self.checker.typed.types.get(subject) {
                sig @ Shape::Function { .. } => Some(sig),
                Shape::Item(_, sig, ..) | Shape::Closure(_, sig, ..) => {
                    Some(self.checker.typed.types.get(sig))
                }
                _ => None,
            };
            if let Some(sig @ Shape::Function { .. }) = direct {
                signatures.push(sig);
            }
        }
        if signatures.is_empty() {
            return Ok(());
        }
        let mut probe = super::Terms::default();
        for (expected_binders, expected_tuple, expected_result) in equations {
            let Shape::Tuple(expected_params) = self.checker.typed.types.get(expected_tuple) else {
                continue;
            };
            let expected_fn = self.checker.typed.types.intern(Shape::Function {
                binders: expected_binders,
                parameters: expected_params,
                result: UNIT,
                unsafe_: false,
                abi: store::Abi::Rust,
                variadic: false,
            });
            let mut found = None;
            let mut ambiguous = false;
            for &signature in &signatures {
                let Shape::Function {
                    binders,
                    parameters,
                    result,
                    ..
                } = signature
                else {
                    continue;
                };
                let candidate_fn = self.checker.typed.types.intern(Shape::Function {
                    binders,
                    parameters,
                    result: UNIT,
                    unsafe_: false,
                    abi: store::Abi::Rust,
                    variadic: false,
                });
                probe.reset();
                if probe
                    .relate(
                        &self.checker.typed.types,
                        candidate_fn.into(),
                        expected_fn.into(),
                        Relation::CallableInference { inputs_only: true },
                        true,
                    )
                    .is_err()
                {
                    continue;
                }
                let result = if binders != 0 && self.checker.typed.types.has_regions(result) {
                    let free = &self
                        .scratch
                        .region_types
                        .summary(&self.checker.typed, result)
                        .free;
                    if free
                        .iter()
                        .any(|&r| matches!(r, Region::Bound { depth: 0, .. }))
                    {
                        continue;
                    }
                    self.scratch.substitutions.reset();
                    self.scratch.substitutions.rewrite(
                        &mut self.checker.typed.types,
                        result,
                        0,
                        &|region, inner| match region {
                            Region::Bound { depth, index } if depth > inner => Region::Bound {
                                depth: depth - 1,
                                index,
                            },
                            _ => region,
                        },
                    )
                } else {
                    result
                };
                match found {
                    None => found = Some(result),
                    Some(previous) if previous == result => {}
                    Some(_) => {
                        ambiguous = true;
                        break;
                    }
                }
            }
            if !ambiguous && let Some(result) = found {
                self.unify(expected_result, result.into(), site)?;
            }
        }
        Ok(())
    }

    // A shared reborrow can shorten a covariant field before the
    // concrete referent is unsized. Keep the destination trait's
    // lifetime arguments invariant during implementation selection.
    fn shared_object_storage(&mut self, site: Site, actual: Term, object: TypeId) -> Term {
        let Some(ty) = actual.concrete() else {
            return actual;
        };
        let types = &self.checker.typed.types;
        let Shape::Aggregate(def, index, regions, args) = types.get(ty) else {
            return actual;
        };
        let Shape::Object(_, bounds) = types.get(object) else {
            return actual;
        };
        if regions == List::EMPTY
            || !types.object_bound_list(bounds).iter().any(|bound| {
                bound
                    .inputs()
                    .is_some_and(|inputs| inputs.binders == 0 && inputs.lifetimes != List::EMPTY)
            })
        {
            return actual;
        }
        let mut inputs = types.region_lists.get(regions).to_vec();
        for (i, region) in inputs.iter_mut().enumerate() {
            if self
                .checker
                .typed
                .contracts
                .nominals
                .get(&def)
                .is_some_and(|nominal| nominal.covariant_lifetime(i))
            {
                let shorter = self.region_var(site, RegionOrigin::Inference);
                self.require_predicate(site, Predicate::Region(*region, shorter));
                *region = shorter;
            }
        }
        let types = &mut self.checker.typed.types;
        let shortened = types.region_lists.intern(&inputs);
        types
            .intern(Shape::Aggregate(def, index, shortened, args))
            .into()
    }

    pub(super) fn relate_object_storage(
        &mut self,
        source: Site,
        concrete: Term,
        object: TypeId,
        shared: bool,
    ) -> Result<()> {
        self.relate_object_storage_at(
            source,
            self.reborrow_source(source),
            concrete,
            object,
            shared,
        )
    }

    pub(super) fn relate_object_storage_at(
        &mut self,
        source: Site,
        lifetime_site: Site,
        concrete: Term,
        object: TypeId,
        shared: bool,
    ) -> Result<()> {
        let Shape::Object(lifetime, bounds) = self.checker.typed.types.get(object) else {
            unreachable!()
        };
        let (concrete, shape) = self.shape(concrete);
        if concrete.concrete().is_none()
            && matches!(shape, Some(Shape::Closure(..)))
            && let Some(signature) = self.object_closure_hint(source, object.into())?
        {
            self.constrain_object_closure(source, concrete, bounds, signature)?;
        }
        // The principal can identify the implementor even without trait
        // arguments. Solve before numeric fallback or completing the
        // referent of a borrowed method result. The finished storage must
        // still satisfy every object bound below.
        if self.checker.for_lowir
            && concrete.concrete().is_none()
            && (matches!(shape, Some(Shape::Aggregate(..) | Shape::Reference(..)))
                || matches!(
                    self.scratch.terms.variable_class(concrete),
                    Some(Class::Integer | Class::Float)
                ))
        {
            self.infer_object_storage_inputs(source, concrete, bounds)?;
            // The coercion fixes the metadata kind now, but a later use of the
            // source may still determine its generic arguments. Prove the
            // conversion with those arguments before publishing the body.
            if matches!(shape, Some(Shape::Aggregate(..) | Shape::Reference(..)))
                && self
                    .scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, concrete)
                    .map_err(|failure| self.checker.error(source, failure.message()))?
                    .is_none()
            {
                self.scratch
                    .object_conversions
                    .ensure()
                    .push(OpenConversion {
                        source,
                        lifetime_site,
                        concrete,
                        object: object.into(),
                        shared,
                    });
                return Ok(());
            }
        }
        let storage = self.finish_term(concrete)?;
        let concrete = if shared {
            self.shared_object_storage(source, storage.into(), object)
                .resolved_type()?
        } else {
            storage
        };
        if let Shape::Object(previous, from) = self.checker.typed.types.get(concrete) {
            self.check_object_upcast(source, concrete, from, bounds)?;
            self.require_predicate(lifetime_site, Predicate::Region(previous, lifetime));
            if from != bounds {
                self.record_object_conversion(source, concrete, object);
            }
            return Ok(());
        }
        if !self.checker.typed.types.sized(concrete)
            && !self.checker.typed.types.contains_projection(concrete)
        {
            return Err(self.checker.error(source, "generic argument must be sized"));
        }
        self.require_capability(
            source,
            concrete,
            Capability::Sized,
            CapabilityCause::Argument,
        )?;
        let count = self.checker.typed.types.object_bound_list(bounds).len();
        let mut captured = None;
        for index in 0..count {
            let bound = self.checker.typed.types.object_bound_list(bounds)[index];
            let subject = if bound.inputs().is_some_and(|inputs| inputs.binders != 0) {
                *captured.get_or_insert_with(|| {
                    self.scratch.substitutions.reset();
                    self.scratch.substitutions.rewrite(
                        &mut self.checker.typed.types,
                        concrete,
                        0,
                        &|region, nesting| match region {
                            Region::Bound { depth, .. } if depth >= nesting => {
                                substitute::shift(region, 1)
                            }
                            _ => region,
                        },
                    )
                })
            } else {
                concrete
            };
            let Some(clause) = self.checker.typed.types.object_clause(subject, bound) else {
                continue;
            };
            let proof_site =
                if matches!(clause.predicate, Predicate::ProjectionEq(..)) && clause.regions > 1 {
                    lifetime_site
                } else {
                    source
                };
            self.prove_object_clause(proof_site, clause)?;
        }
        if self.checker.graph.has_source_sysroot()
            && self.checker.typed.aggregates.has_projected_fields
            && self.checker.typed.types.has_parameters(concrete)
        {
            self.scratch
                .trait_work
                .storage_outlives
                .get_or_insert_with(Box::default)
                .insert(concrete);
        }
        self.require_predicate(lifetime_site, Predicate::Type(concrete, lifetime));
        // Lowering looks up the table using the original place type.
        self.record_object_conversion(source, storage, object);
        Ok(())
    }

    fn infer_object_storage_inputs(
        &mut self,
        site: Site,
        subject: Term,
        bounds: List,
    ) -> Result<()> {
        use declarations::traits::TraitProof;

        let count = self.checker.typed.types.object_bound_list(bounds).len();
        for index in 0..count {
            let bound = self.checker.typed.types.object_bound_list(bounds)[index];
            let ObjectBound::Equality(member, inputs, result) = bound else {
                continue;
            };
            if inputs.binders != 0 {
                continue;
            }
            self.prepare_trait_assumptions()?;
            TraitProof::infer_open_member_equation(
                self.checker,
                site,
                &mut self.scratch.terms,
                &self.scratch.trait_work.assumptions,
                subject,
                (member, inputs.lifetimes, inputs.arguments, result),
            )?;
        }
        if self.scratch.terms.find_root(subject).concrete().is_none() {
            let types = &self.checker.typed.types;
            if let Some(goal) = types
                .object_bound_list(bounds)
                .iter()
                .find_map(|&bound| Goal::object_input(types, bound, subject))
            {
                self.prove_body_trait(site, &goal)?;
            }
        }
        Ok(())
    }

    fn constrain_object_closure(
        &mut self,
        source: Site,
        closure: Term,
        bounds: List,
        signature: Term,
    ) -> Result<()> {
        let definition = self
            .checker
            .typed
            .types
            .object_bound_list(bounds)
            .iter()
            .find_map(|bound| {
                let (ObjectBound::Principal(def, _) | ObjectBound::Supertrait(def, _)) = *bound
                else {
                    return None;
                };
                self.checker.graph.call_trait(def).map(|kind| (kind, def))
            });
        let Some((_, definition)) = definition else {
            if let Some(Shape::Closure(_, actual, ..)) = self.shape(closure).1 {
                self.relate(actual, signature, Relation::ClosureInference, source)?;
            }
            return Ok(());
        };
        let goal = Goal {
            definition,
            subject: closure,
            assumption_only: false,
            origin: None,
            arguments: vec![Argument::Type(signature)],
            lifetimes: List::EMPTY,
        };
        if matches!(self.prove_body_trait(source, &goal)?, Outcome::Missing) {
            return Err(self.callable_proof_failure(source, UNSATISFIED));
        }
        Ok(())
    }

    pub(super) fn record_object_conversion(
        &mut self,
        source: Site,
        concrete: TypeId,
        object: TypeId,
    ) {
        if !self.checker.for_lowir {
            return;
        }
        let crate_data = &mut self.checker.typed;
        let types = &crate_data.types;
        match types.get(object) {
            Shape::Object(_, bounds) => {
                // Header-only tables still need a runtime key when the
                // concrete storage can carry regions, including after
                // specialization or normalization.
                if crate_data.aggregates.destructors.is_empty()
                    && !types.has_regions(concrete)
                    && !types.has_parameters(concrete)
                    && !types.contains_projection(concrete)
                    && !matches!(types.get(concrete), Shape::Opaque(..))
                    && crate_data
                        .traits
                        .object_slots(self.checker.graph, types, bounds)
                        .next()
                        .is_none()
                {
                    return;
                }
            }
            Shape::Parameter(..) | Shape::Projection(..) => {}
            _ => return,
        }
        if self.scratch.retain_template && crate_data.types.has_parameters(object) {
            self.scratch.template_types.push(object);
        }
        let types = crate_data.types.lists.intern(&[concrete, object]);
        crate_data.body_features.object_conversions = true;
        crate_data
            .links
            .push((source, NodeLink::ObjectConversion(types)));
    }

    fn check_object_upcast(
        &mut self,
        source: Site,
        object: TypeId,
        from: List,
        to: List,
    ) -> Result<()> {
        let count = self.checker.typed.types.object_bound_list(to).len();
        let mut intrinsic = None;
        for index in 0..count {
            let types = &self.checker.typed.types;
            let need = types.object_bound_list(to)[index];
            let available = types.object_bound_list(from);
            match need {
                ObjectBound::Principal(definition, inputs) => {
                    if available.iter().any(|bound| {
                        matches!(*bound, ObjectBound::Principal(def, actual) | ObjectBound::Supertrait(def, actual)
                            if def == definition && actual == inputs)
                    }) {
                        continue;
                    }
                    let same_trait = available.iter().any(|bound| {
                        matches!(*bound, ObjectBound::Principal(def, _) | ObjectBound::Supertrait(def, _)
                            if def == definition)
                    });
                    if same_trait {
                        let assumptions = intrinsic.get_or_insert_with(|| self.intrinsic_object_contract(object));
                        self.prove_upcast_application(source, object, definition, inputs, assumptions)?;
                        continue;
                    }
                    if !same_trait && inputs.binders == 0 {
                        let goal = object_application(object, definition, inputs);
                        let goal = Goal::from_application(types, goal);
                        if matches!(self.prove_body_trait(source, &goal)?, Outcome::Proven(_)) {
                            return Err(self.checker.error(source, "trait object upcast requires an intrinsic supertrait bound"));
                        }
                    }
                    return Err(self.checker.error(source, UNSATISFIED));
                }
                ObjectBound::Marker(definition) => {
                    if !available.iter().any(|bound| {
                        matches!(*bound, ObjectBound::Marker(def) | ObjectBound::InheritedMarker(def) if def == definition)
                    }) {
                        return Err(self.checker.error(source, UNSATISFIED));
                    }
                }
                ObjectBound::Equality(member, inputs, result) if !available.contains(&need) => {
                    let assumptions = intrinsic.get_or_insert_with(|| self.intrinsic_object_contract(object));
                    self.prove_upcast_equality(source, object, (member, inputs, result), assumptions)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn intrinsic_object_contract(&mut self, object: TypeId) -> Assumptions {
        let mut assumptions = Assumptions::default();
        assumptions.extend_object_contract(
            &mut self.checker.typed.types,
            object,
            &mut self.scratch.substitutions,
        );
        assumptions
    }

    fn prove_upcast_equality(
        &mut self,
        site: Site,
        object: TypeId,
        (member, mut inputs, mut result): (DefId, ObjectInputs, TypeId),
        assumptions: &Assumptions,
    ) -> Result<()> {
        if inputs.binders != 0 {
            let lifetimes: Vec<_> = (0..inputs.binders)
                .map(|_| self.region_var(site, RegionOrigin::QuantifiedUniversal(1)))
                .collect();
            let types = &mut self.checker.typed.types;
            let left = types.intern(Shape::Projection(
                member,
                UNIT,
                inputs.lifetimes,
                inputs.arguments,
            ));
            let clause = Clause {
                regions: inputs.binders,
                predicate: Predicate::ProjectionEq(left, result),
            };
            let Predicate::ProjectionEq(left, right) =
                clause.open(types, &mut self.scratch.substitutions, &lifetimes)
            else {
                unreachable!()
            };
            let Shape::Projection(_, _, lifetimes, arguments) = types.get(left) else {
                unreachable!()
            };
            inputs.lifetimes = lifetimes;
            inputs.arguments = arguments;
            result = right;
        }
        let projection = self.checker.typed.types.intern(Shape::Projection(
            member,
            object,
            inputs.lifetimes,
            inputs.arguments,
        ));
        let mut types = [projection, result];
        assumptions.normalize_equations(self.checker, site, &mut types, 0)?;
        if types[0] == projection {
            return Err(self.checker.error(site, "incompatible types"));
        }
        self.unify(types[0].into(), types[1].into(), site)
    }

    fn prove_upcast_application(
        &mut self,
        site: Site,
        object: TypeId,
        definition: DefId,
        inputs: ObjectInputs,
        assumptions: &Assumptions,
    ) -> Result<()> {
        let mut application = object_application(UNIT, definition, inputs);
        if inputs.binders != 0 {
            let lifetimes: Vec<_> = (0..inputs.binders)
                .map(|_| self.region_var(site, RegionOrigin::QuantifiedUniversal(1)))
                .collect();
            let clause = Clause {
                regions: inputs.binders,
                predicate: Predicate::Trait(application),
            };
            let Predicate::Trait(opened) = clause.open(
                &mut self.checker.typed.types,
                &mut self.scratch.substitutions,
                &lifetimes,
            ) else {
                unreachable!()
            };
            application = opened;
        }
        application.subject = object;
        let mut goal = Goal::from_application(&self.checker.typed.types, application);
        goal.assumption_only = true;
        if !matches!(
            self.prove_trait(site, &goal, Some(assumptions), None, None)?,
            Outcome::Proven(_)
        ) {
            return Err(self.checker.error(site, UNSATISFIED));
        }
        Ok(())
    }
}

fn object_application(subject: TypeId, definition: DefId, inputs: ObjectInputs) -> Application {
    Application {
        definition,
        subject,
        lifetimes: inputs.lifetimes,
        arguments: inputs.arguments,
    }
}
