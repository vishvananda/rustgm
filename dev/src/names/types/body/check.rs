use super::{
    Body, BodyScratch, Checker, DefId, Function, IntType, Kind, ModuleId, Primitive, Result, Shape,
    Site, Term, TypeId, UnsafeContext, resumable, site_key,
};

impl Body<'_, '_> {
    pub(super) fn check_const_query_capture(&self, site: Site) -> Result<()> {
        if self.const_query
            && self.return_type.is_none()
            && self.checker.references.get(&site).is_some_and(|def| {
                matches!(
                    self.checker.graph.def(*def).kind,
                    Kind::Local | Kind::Parameter
                ) && !self.scratch.locals.contains_key(def)
            })
        {
            let message = if self.const_argument.legacy {
                "legacy const argument cannot use a runtime value"
            } else {
                "unsupported value declaration"
            };
            return Err(self.checker.error(site, message));
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn bodies(&mut self) -> Result<()> {
        self.register_global_assembly_bodies();
        let mut scratch = BodyScratch::default();
        let mut inspection_proof = None;
        if self.inspect_traits {
            // Discriminants are declaration expressions. Publish their
            // selected constants before collecting executable body types.
            self.check_discriminant_bodies(&mut scratch)?;
            self.prepare_callable_annotations()?;
        }
        self.start_opaque_readiness();
        let functions_first = self.listing.semantics
            || self.for_lowir
                && self.graph.has_source_memory()
                && !self.status.reserved_initializers;
        let (mut function, mut initializer) = (0, 0);
        // Each body, with its closures, is one item for trait work.
        let budgets = self.start_item_trait_budgets();
        loop {
            self.next_item_trait_budget(budgets);
            let next_fn = self.typed.functions.get(function).copied();
            let next_init = self.typed.initializers.get(initializer).copied();
            let offsets = self.typed.fact_offsets()?;
            let facts = u32::try_from(self.typed.body_facts.len())?;
            let contract_start = (self.typed.contracts.uses.len(), self.typed.regions.len());
            match (next_fn, next_init) {
                (None, None) => break,
                (Some(f), next) if functions_first || next.is_none_or(|init| f.def < init.def) => {
                    if self.replay_const_function(f.def) {
                        scratch.transfer_seen = false;
                    } else if !self.restore_opaque_body(function, &mut scratch)? {
                        self.enter_opaque_body(function);
                        let defining = self.opaque_body_start(f.def)?;
                        self.type_function_body(
                            function,
                            f,
                            &mut scratch,
                            contract_start.0,
                            false,
                        )?;
                        if let Some(starts) = defining {
                            self.close_defining_body(function, &starts, scratch.transfer_seen)?;
                        }
                        self.leave_opaque_body(function);
                    }
                    if self.inspect_traits || self.listing.types {
                        self.check_inspected_capabilities(
                            f.body,
                            f.def,
                            Some(f.signature),
                            contract_start,
                            &mut inspection_proof,
                        )?;
                    }
                    self.typed.functions[function].facts = facts;
                    self.const_facts
                        .record_function(f.def, offsets, self.typed.fact_offsets()?);
                    function += 1;
                }
                (_, Some(init)) => {
                    if self.replay_initializer(initializer) {
                        scratch.transfer_seen = false;
                    } else {
                        let module = Body::owner_module(self, init.def);
                        let binder = self.body_binders.remove(&init.value);
                        let owner = self.typed.traits.constant_environment(init.def);
                        let arity = self
                            .typed
                            .contracts
                            .arities
                            .get(&init.def)
                            .copied()
                            .unwrap_or(0);
                        let mut body =
                            Body::new(self, &mut scratch, init.value, module, None, binder);
                        body.initializer = Some(init.def);
                        if let Some(owner) = owner {
                            body.start_trait_assumptions(owner, arity)?;
                            // A borrowed constant can rely on an outlives
                            // clause of a projected element in its storage.
                            if body.checker.typed.types.has_regions(init.ty) {
                                body.retain_storage_outlives(init.ty);
                            }
                        }
                        body.expect(init.value, init.ty.into(), init.value, true)?;
                        body.finish()?;
                    }
                    self.prepare_applications()?;
                    if self.inspect_traits || self.listing.types {
                        self.check_inspected_capabilities(
                            init.value,
                            init.def,
                            None,
                            contract_start,
                            &mut inspection_proof,
                        )?;
                    }
                    self.const_facts.record_initializer(offsets, &self.typed)?;
                    self.publish_dependent_const_arguments(initializer);
                    self.typed.initializers[initializer].facts = facts;
                    initializer += 1;
                }
                _ => unreachable!(),
            }
            if self.requests.bodies {
                if scratch.transfer_seen
                    && (!self.typed.aggregates.destructors.is_empty()
                        || !self.typed.templates.is_empty())
                {
                    self.typed.transfer_bodies.push(facts);
                }
                self.typed.body_facts.push(offsets);
            }
            self.finish_closures(&mut scratch)?;
        }
        self.finish_item_trait_budgets(budgets);
        if self.requests.bodies {
            self.typed.body_facts.push(self.typed.fact_offsets()?);
        }
        self.finish_closure_collection();
        self.check_named_opaque_definitions()?;
        self.opaque_readiness = None;
        self.body_regions.annotations = None;
        if !self.inspect_traits {
            self.check_discriminant_bodies(&mut scratch)?;
        }
        self.release_constant_value_scratch();
        self.validate_transmute_sizes()?;
        if self.for_lowir {
            self.complete_text_patterns()?;
        }
        self.complete_constants()?;
        if self.flow.regions {
            self.complete_promotions()?;
        }
        self.complete_text_patterns()?;
        self.typed
            .patterns
            .classify(0, &self.typed.types, &self.typed.aggregates)?;
        self.check_coverage()?;
        self.check_dead_places()?;
        // Selecting storage for hidden lifetimes requires a proof of the
        // enclosing body. Type inspection stops before this region check,
        // including when the function returns a closure.
        if self.flow.regions
            && !self.listing.semantics
            && !self.flow.patterns
            && !self.listing.types
        {
            self.typed.close_opaque_captures(self.graph)?;
        }
        // Instance discovery can build ordinary bodies to select cleanup
        // recipes. The CFG builder uses indexed pattern sites in that path.
        // Pattern inspection writes match records in selection order.
        self.typed.patterns.sort_sites(!self.flow.patterns);
        let mut opaque_storage = super::super::instances::OpaqueStorage::default();
        if self.requests.bodies && !self.listing.types {
            if self.for_lowir && self.typed.await_variants.is_some() {
                opaque_storage.prepare_projected_futures(self)?;
            }
            self.typed
                .prepare_generator_frames(self.graph, self.for_lowir)?;
            self.check_future_markers()?;
        }
        if self.listing.types
            && (!self.typed.initializers.is_empty()
                || !self.typed.aggregates.destructors.is_empty()
                || self.typed.body_features.object_conversions)
        {
            self.typed.check_constant_types(self.graph)?;
        }
        if self.for_lowir && self.typed.inline_constants.is_some() {
            self.typed
                .check_inline_regions(self.graph, self.constants.inspect)?;
        }
        if let Some(library) = self.library.filter(|library| library.publish_metadata) {
            self.typed
                .plan_metadata(self.graph, library, self.attributes.as_ref())?;
            self.prepare_metadata_object_interfaces()?;
        }
        if self.for_lowir
            && !self.constants.inspect
            && !self.listing.types
            && (!self.typed.templates.is_empty()
                || self.typed.traits.constants.is_some()
                || self.typed.body_features.direct_source_call
                || self.typed.body_features.object_conversions
                || self.executable_start().is_some()
                || self.needs_unwind_runtime()
                || self.typed.types.has_object_types()
                    && (self.typed.types.portable_objects
                        || self.graph.call_traits.is_some()
                        || !self.typed.aggregates.destructors.is_empty()))
        {
            self.typed.template_type_count = self.typed.types.shapes.len();
            let main = (!self.graph.modules.no_main)
                .then(|| self.graph.main_binding())
                .flatten();
            let entries = self
                .library
                .map(|library| library.entries(main, &self.typed))
                .transpose()?;
            let mut entries = entries.unwrap_or_else(|| main.into_iter().collect());
            entries.extend(self.graph.global_assembly.iter().map(|&(def, _)| def));
            let statics = self
                .library
                .map(|library| library.static_entries(self.graph, &self.typed));
            let instances = self.select_instances(
                &entries,
                statics.as_deref().unwrap_or_default(),
                opaque_storage,
            );
            self.typed.instances = Some(instances);
        }
        self.typed.traits.release_candidate_arguments();
        if self.requests.bodies && !self.listing.types {
            return Ok(());
        }
        self.typed
            .links
            .sort_unstable_by_key(|fact| site_key(fact.0));
        self.typed
            .operations
            .sort_unstable_by_key(|fact| site_key(fact.0));
        self.typed.adjustments.sort_by_key(|fact| site_key(fact.0));
        self.typed
            .scalars
            .sort_unstable_by_key(|fact| site_key(fact.site));
        Ok(())
    }

    pub(in crate::names::types) fn type_function_body(
        &mut self,
        index: usize,
        f: Function,
        scratch: &mut BodyScratch,
        use_start: usize,
        const_query: bool,
    ) -> Result<()> {
        if self
            .graph
            .global_assembly
            .binary_search_by_key(&f.def, |&(def, _)| def)
            .is_ok()
        {
            return self.type_global_assembly(f, scratch);
        }
        let Shape::Function {
            binders,
            mut result,
            unsafe_,
            abi,
            ..
        } = self.typed.types.get(f.signature)
        else {
            unreachable!()
        };
        let binder = self.body_binders.remove(&f.body);
        let module = Body::owner_module(self, f.def);
        scratch.retain_template = self.typed.templates.contains_key(&f.def);
        let mut body = Body::new(self, scratch, f.body, module, Some(result.into()), binder);
        body.execution.propagates_unwind =
            abi.permits_unwind() && body.checker.graph.source_options.unwind;
        body.const_query = const_query;
        body.execution.const_function = (body.checker.graph.has_source_sysroot()
            || !body.checker.graph.source_intrinsics.is_empty())
            && body
                .checker
                .typed
                .can_eval_function(body.checker.graph, f.def, f.source);
        body.scratch.closure_parent = body.scratch.retain_template.then_some(f.def);
        body.scratch.closure_contract_owner = Some(f.def);
        if !body.checker.typed.target_features(f.def).is_empty() {
            body.scratch.target_feature_owner = Some(f.def);
        }
        body.universal_slots = body
            .checker
            .typed
            .contracts
            .body_universals
            .get(&f.def)
            .copied()
            .unwrap_or(binders);
        if unsafe_ && !body.checker.typed.target_features(f.def).implicit_safety() {
            if body.checker.for_lowir || body.checker.listing.types {
                body.unsafe_context = UnsafeContext::Function;
            } else if body.rust_associated_callable(f.def) {
                body.unsafe_context = UnsafeContext::Block;
            }
        }
        if body.checker.inspect_generics {
            body.retain_family_result_regions(f, result, binders, use_start);
        }
        if body.checker.listing.semantics {
            body.inherent_owner = body.checker.inherent.methods.get(&f.def).copied();
        }
        body.start_function_assumptions(f, binders)?;
        body.retain_signature_projection_assumptions(f)?;
        body.check_privacy(f.source, f.signature)?;
        let mut written = None;
        if let Some(Shape::Function {
            parameters,
            result: output,
            ..
        }) = body.checker.assumed_method_signature(
            f.source,
            f.def,
            &body.scratch.trait_work.assumptions,
        ) {
            written = Some(parameters);
            result = output;
            body.return_type = Some(output.into());
        }
        let mut normalized_inputs = false;
        for index in f.parameters.0..f.parameters.1 {
            let parameter = body.checker.typed.parameters[index as usize];
            let pattern = f.body.child(parameter.source);
            let input = written.map_or(parameter.ty, |parameters| {
                body.checker.typed.types.lists.get(parameters)[parameter.index as usize]
            });
            let ty = body.normalize_parameter_type(pattern, input)?;
            if ty != parameter.ty
                && body.checker.for_lowir
                && !body.scratch.retain_template
                && !body.checker.typed.types.has_parameters(ty)
            {
                // A default argument can project through a bound lifetime
                // even in a monomorphic function. Use the body's proven
                // type for both the native local and its signature.
                body.checker.typed.parameters[index as usize].ty = ty;
                normalized_inputs = true;
            }
            if !body.direct_pattern(pattern) {
                body.select_binding(pattern, ty.into(), false, None)?;
            } else if (body.checker.flow.loans || ty != parameter.ty)
                && let Some(def) = parameter.def
            {
                body.scratch.locals.insert(def, ty.into());
            }
        }
        let generated = body.async_function_output(f.def, result);
        let (expected, native_result) = if let Some(output) = generated {
            body.suspension = resumable::Suspension::AsyncFunction;
            let expected = if let Shape::Opaque(outer, ..) = body.checker.typed.types.get(result)
                && body
                    .checker
                    .typed
                    .opaque_returns
                    .as_ref()
                    .is_some_and(|returns| returns.indices(f.def).any(|index| index != outer.index))
            {
                body.async_return_expectation(f.def, outer, output)?
            } else {
                output.into()
            };
            body.return_type = Some(expected);
            (expected, body.checker.listing.types.then_some(output))
        } else {
            body.check_body_result(f, result)?
        };
        let value = body.expect(f.body, expected, f.body, true)?;
        if generated.is_some() && !body.checker.listing.types {
            body.checker.require_poll_contract(f.source)?;
        }
        body.retain_mutable_family_return(f.def, value.term, expected);
        body.finish()?;
        body.retain_source_resume_body_regions(f);
        let async_output =
            generated.map(|output| body.return_type.and_then(Term::concrete).unwrap_or(output));
        let native_result = if generated.is_some() {
            native_result
        } else {
            self.typed
                .opaque_returns
                .as_ref()
                .and_then(|returns| returns.body_result(f.def))
                .or(native_result)
        };
        if !self.inspect_generics && (normalized_inputs || native_result.is_some()) {
            let Shape::Function {
                mut parameters,
                unsafe_,
                abi,
                variadic,
                ..
            } = self.typed.types.get(f.signature)
            else {
                unreachable!()
            };
            if normalized_inputs {
                let inputs = self.typed.parameters
                    [f.parameters.0 as usize..f.parameters.1 as usize]
                    .iter()
                    .map(|parameter| parameter.ty)
                    .collect::<Vec<_>>();
                parameters = self.typed.types.lists.intern(&inputs);
            }
            let result = native_result.unwrap_or(result);
            self.typed.functions[index].signature = self.typed.types.intern(Shape::Function {
                binders,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            });
        }
        if let Some(output) = async_output {
            self.finish_async_function(f, result, output)?;
            if self.typed.templates.contains_key(&f.def) && self.typed.types.has_parameters(output)
            {
                scratch.template_types.push(output);
            }
        }
        for index in f.parameters.0 as usize..f.parameters.1 as usize {
            let ty = self.typed.parameters[index].ty;
            self.prepare_storage_use(ty)?;
        }
        self.prepare_applications()?;
        if let Some(template) = self.typed.templates.get_mut(&f.def) {
            scratch.template_types.sort_unstable_by_key(|ty| ty.index());
            scratch.template_types.dedup();
            template.types.extend_from_slice(&scratch.template_types);
            scratch.template_types.clear();
            scratch.retain_template = false;
        }
        Ok(())
    }

    fn check_discriminant_bodies(&mut self, scratch: &mut BodyScratch) -> Result<()> {
        let budgets = self.start_item_trait_budgets();
        for index in 0..self.typed.aggregates.nominals.len() {
            let nominal = &self.typed.aggregates.nominals[index];
            let Shape::Aggregate(def, _, _, _) = self.typed.types.get(nominal.ty) else {
                unreachable!()
            };
            let module = Body::owner_module(self, def);
            let ty = Primitive::Integer(nominal.repr.integer.unwrap_or(IntType::Isize)).ty();
            for index in nominal.variants.clone() {
                let variant = &self.typed.aggregates.variants[index as usize];
                let Some(expression) = variant.expression else {
                    continue;
                };
                let expression = variant.source.child(expression);
                let offsets = self.typed.fact_offsets()?;
                self.next_item_trait_budget(budgets);
                if !self.replay_discriminant(index) {
                    let mut body = Body::new(self, scratch, expression, module, None, None);
                    body.const_argument.in_discriminant = true;
                    body.expect(expression, ty.into(), expression, true)?;
                    body.finish()?;
                }
                self.prepare_applications()?;
                self.const_facts
                    .record_discriminant(index, offsets, &self.typed)?;
            }
        }
        self.finish_item_trait_budgets(budgets);
        Ok(())
    }

    pub(in crate::names::types) fn type_const_query(
        &mut self,
        scratch: &mut BodyScratch,
        source: Site,
        ty: TypeId,
        module: ModuleId,
        (initializer, legacy_argument): (Option<DefId>, bool),
    ) -> Result<bool> {
        let owner = initializer.and_then(|def| self.typed.traits.constant_environment(def));
        let arity = initializer
            .and_then(|def| self.typed.contracts.arities.get(&def).copied())
            .unwrap_or(0);
        let binder = self.body_binders.get(&source).cloned();
        let mut body = Body::new(self, scratch, source, module, None, binder);
        body.const_query = true;
        body.const_argument.legacy = legacy_argument;
        body.initializer = initializer;
        if let Some(owner) = owner {
            body.start_trait_assumptions(owner, arity)?;
        }
        body.expect(source, ty.into(), source, true)?;
        body.finish()?;
        let checked_body = body.const_argument.needs_substitution;
        self.prepare_applications()?;
        Ok(checked_body)
    }
}
