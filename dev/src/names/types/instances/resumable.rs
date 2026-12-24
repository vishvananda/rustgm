use super::{
    Argument, BodyUse, Checker, DefId, Instance, InstanceSubstitution, List, Missing, Result,
    Selection, Shape, Site, Substitution, TypeId, Work, dependencies, object,
};

struct PinnedSignature {
    receiver: TypeId,
    second: TypeId,
    result: TypeId,
    binders: u32,
    unsafe_: bool,
    abi: super::store::Abi,
    variadic: bool,
}

impl Selection {
    pub(super) fn canonical_future_frame(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        pointee: TypeId,
    ) -> Result<TypeId> {
        let mut frame = self.opaque_storage.reveal(
            checker,
            &mut self.terms,
            &mut self.trait_proof,
            site,
            pointee,
        )?;
        if let Shape::Future(id, _, arguments) = checker.typed.types.get(frame)
            && checker.typed.async_function(id.owner).is_some()
            && checker.typed.generator_body(frame).is_none()
        {
            let arguments = self.normalize(&mut checker.typed.types, arguments)?;
            if let Some(shape) = checker.typed.named_future_storage(id, arguments)
                && let Some(canonical) = checker.typed.types.find_shape(shape)
                && checker.typed.generator_body(canonical).is_some()
            {
                let storage = checker
                    .typed
                    .types
                    .opaque_storage
                    .get_or_insert_with(Box::default);
                storage.insert(frame, canonical);
                storage.insert(pointee, canonical);
                frame = canonical;
            }
        }
        Ok(frame)
    }

    pub(super) fn reveal_pinned_resume_receiver(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        method: DefId,
        signature: TypeId,
    ) -> Result<()> {
        use crate::names::source_bindings::Role;
        if [Role::CoroutineResume, Role::FuturePoll]
            .into_iter()
            .any(|role| checker.graph.role(role) == Some(method))
            && let Some(pointee) = checker
                .typed
                .pinned_resume_receiver(checker.graph, signature)
        {
            self.canonical_future_frame(checker, site, pointee)?;
        }
        Ok(())
    }

    pub(super) fn resumable_object_entry(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        method: DefId,
        concrete: TypeId,
    ) -> Result<Option<DefId>> {
        use crate::names::source_bindings::Role;
        let future_poll = checker.graph.role(Role::FuturePoll) == Some(method);
        let coroutine_resume = checker.graph.role(Role::CoroutineResume) == Some(method);
        if !future_poll && !coroutine_resume {
            let revealed = checker.typed.types.revealed(concrete).unwrap_or(concrete);
            if matches!(checker.typed.types.get(revealed), Shape::Generator(..))
                && checker
                    .graph
                    .iteration
                    .as_deref()
                    .is_some_and(|(header, _)| header.iterator.method == method)
            {
                return self
                    .select_generated_resume(checker, site, method, revealed, None)
                    .map(Some);
            }
            return Ok(None);
        }
        let frame = self.canonical_future_frame(checker, site, concrete)?;
        if future_poll && matches!(checker.typed.types.get(frame), Shape::Future(..)) {
            let signature = Self::future_poll_signature(checker, site, method, frame)?;
            if let Some(target) = checker.typed.async_drop_target(checker.graph, frame) {
                let arguments = checker.typed.types.arguments.intern(&[frame.into()]);
                let item = checker.typed.types.intern(Shape::Item(
                    method,
                    signature,
                    arguments,
                    List::EMPTY,
                ));
                self.select_async_drop_poll(
                    checker,
                    site,
                    (method, item, signature),
                    (frame, target),
                )?;
                return Ok(Some(self.instances.symbols[&item]));
            }
            return self
                .select_generated_resume(checker, site, method, frame, Some(signature))
                .map(Some);
        }
        if coroutine_resume && matches!(checker.typed.types.get(frame), Shape::Coroutine(..)) {
            let signature = Self::coroutine_resume_signature(checker, site, method, frame)?;
            return self
                .select_generated_resume(checker, site, method, frame, Some(signature))
                .map(Some);
        }
        Ok(None)
    }

    fn pinned_method_signature(
        checker: &mut Checker<'_>,
        site: Site,
        method: DefId,
        frame: TypeId,
    ) -> Result<PinnedSignature> {
        if checker.typed.definitions[method.index()].is_none() {
            checker.demand_imported_declaration(method, site)?;
        }
        let original = checker.typed.definition_type(method)?;
        let types = &mut checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(original) else {
            return Err(Missing("resumable method item").into());
        };
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = types.get(signature)
        else {
            return Err(Missing("resumable method signature").into());
        };
        let [pin, second] = *types.lists.get(parameters) else {
            return Err(Missing("resumable method parameters").into());
        };
        let Shape::Aggregate(pin_def, pin_nominal, pin_regions, pin_args) = types.get(pin) else {
            return Err(Missing("resumable method pin").into());
        };
        let [Argument::Type(orig_ref)] = *types.arguments.get(pin_args) else {
            return Err(Missing("resumable method reference").into());
        };
        let Shape::Reference(true, ref_region, _) = types.get(orig_ref.resolved_type()?) else {
            return Err(Missing("resumable method mutable reference").into());
        };
        let reference = types.intern(Shape::Reference(true, ref_region, frame));
        let pin_args = types.arguments.intern(&[reference.into()]);
        let receiver = types.intern(Shape::Aggregate(
            pin_def,
            pin_nominal,
            pin_regions,
            pin_args,
        ));
        Ok(PinnedSignature {
            receiver,
            second,
            result,
            binders,
            unsafe_,
            abi,
            variadic,
        })
    }

    fn future_poll_signature(
        checker: &mut Checker<'_>,
        site: Site,
        method: DefId,
        frame: TypeId,
    ) -> Result<TypeId> {
        let output = checker
            .typed
            .future_output(frame)
            .ok_or(Missing("future output"))?;
        let base = Self::pinned_method_signature(checker, site, method, frame)?;
        let types = &mut checker.typed.types;
        let Shape::Aggregate(poll_def, poll_nominal, poll_regions, _) = types.get(base.result)
        else {
            return Err(Missing("future poll result").into());
        };
        let poll_args = types.arguments.intern(&[output.into()]);
        let result = types.intern(Shape::Aggregate(
            poll_def,
            poll_nominal,
            poll_regions,
            poll_args,
        ));
        let parameters = types.lists.intern(&[base.receiver, base.second]);
        Ok(types.intern(Shape::Function {
            binders: base.binders,
            parameters,
            result,
            unsafe_: base.unsafe_,
            abi: base.abi,
            variadic: base.variadic,
        }))
    }

    fn coroutine_resume_signature(
        checker: &mut Checker<'_>,
        site: Site,
        method: DefId,
        frame: TypeId,
    ) -> Result<TypeId> {
        let [input, item, output] = checker
            .typed
            .coroutine_types(frame)
            .ok_or(Missing("coroutine types"))?;
        let base = Self::pinned_method_signature(checker, site, method, frame)?;
        let types = &mut checker.typed.types;
        let Shape::Aggregate(state_def, state_nominal, state_regions, _) = types.get(base.result)
        else {
            return Err(Missing("coroutine resume result").into());
        };
        let state_args = types.arguments.intern(&[item.into(), output.into()]);
        let result = types.intern(Shape::Aggregate(
            state_def,
            state_nominal,
            state_regions,
            state_args,
        ));
        let parameters = types.lists.intern(&[base.receiver, input]);
        Ok(types.intern(Shape::Function {
            binders: base.binders,
            parameters,
            result,
            unsafe_: base.unsafe_,
            abi: base.abi,
            variadic: base.variadic,
        }))
    }

    pub(super) fn select_generated_resume(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        method: DefId,
        frame: TypeId,
        signature: Option<TypeId>,
    ) -> Result<DefId> {
        let Some(body) = checker.typed.generator_body(frame) else {
            return Err(checker.error(site, "resumption requires a specialized frame"));
        };
        let panics = body.runtime_panics(checker.graph.source_options.unwind);
        let facts = body.local_facts();
        let arguments = checker.typed.types.arguments.intern(&[frame.into()]);
        let identity = (method, arguments, List::EMPTY, None);
        if let Some(&index) = self.identities.get(&identity) {
            return Ok(self.instances.bodies[index].symbol);
        }
        let index = self.instances.bodies.len();
        let symbol = checker.graph.definitions.len() + index;
        if index == self.body_limit || symbol >= object::CallableTarget::SYMBOL_BASE {
            return Err(checker.error(site, "generic instantiation body limit exceeded"));
        }
        self.storage.charge(size_of::<Instance>(), checker, site)?;
        let symbol = DefId::new(symbol);
        let signature = match signature {
            Some(signature) => signature,
            None => checker.typed.generator_resume_signature(frame)?,
        };
        let enclosing = self
            .resumable_frames
            .as_ref()
            .and_then(|frames| frames.1.get(&frame))
            .copied();
        let imported_closure = self.opaque_storage.imported_closure_instance(frame);
        let closure_arguments = imported_closure.as_ref().map(|instance| instance.arguments);
        let substitution = if let Some(owner) = enclosing
            .map(|index| &mut self.instances.bodies[index])
            .or(imported_closure)
        {
            let substitution = &mut owner.substitution;
            let bytes = substitution.reuse_storage();
            self.storage.charge(bytes, checker, site)?;
            substitution.reuse(bytes)
        } else {
            InstanceSubstitution::Owned(Substitution::default())
        };
        self.instances.bodies.push(Instance {
            def: method,
            symbol,
            signature,
            ordinal: u32::try_from(self.next_instance_ordinal)?,
            arguments,
            substitution,
            capture_calls: None,
            use_kind: BodyUse::Referenced,
        });
        self.next_instance_ordinal += 1;
        self.identities.insert(identity, index);
        let imported = if let Some((def, _)) = checker.typed.imported_async_closure_frame(frame) {
            self.dependencies
                .resume(&checker.typed, def)
                .map(|range| (def, range))
        } else {
            checker.typed.frame_owner(frame).and_then(|def| {
                if checker.typed.async_closure_owner(frame).is_some() {
                    return Some((def, self.dependencies.template(&checker.typed, def)));
                }
                self.dependencies
                    .resume(&checker.typed, def)
                    .map(|range| (def, range))
            })
        };
        // An authored block's links are selected with its enclosing body.
        // Its generated resume symbol may need that caller's exact instance
        // even when the item has the same type in several other callers.
        if imported.is_none()
            && let Some(facts) = facts
        {
            let scope = if let Some(owner) = enclosing {
                Some(self.instances.bodies[owner].symbol)
            } else {
                let owners = self.resume_owners.get_or_insert_with(|| {
                    let typed = &checker.typed;
                    Box::new(
                        typed
                            .functions
                            .iter()
                            .chain(&typed.closures)
                            .map(|function| (function.facts, function.def))
                            .chain(typed.initializers.iter().map(|init| (init.facts, init.def)))
                            .collect(),
                    )
                });
                owners.get(&facts).copied()
            };
            if let Some(scope) = scope {
                self.instances
                    .resume_scopes
                    .get_or_insert_with(Box::default)
                    .insert(symbol, scope);
            }
        }
        if self.cleanups.is_some() || imported.is_some() {
            let (def, range) = imported.unwrap_or((method, dependencies::Range::raw(None)));
            let arguments = closure_arguments.unwrap_or_else(|| {
                enclosing.map_or(arguments, |owner| self.instances.bodies[owner].arguments)
            });
            *self.active.entry(def).or_default() += 1;
            self.work.push(Work {
                def,
                instance: Some(index),
                arguments,
                next: range.next,
                end: range.end,
                cleanup: None,
                closure_start: u32::try_from(self.closure_demands.len())?,
                direct_start: u32::try_from(self.direct_closures.len())?,
                direct_next: u32::try_from(self.direct_closures.len())?,
                value_start: u32::try_from(self.value_callables.len())?,
                completed_inline: false,
                links: range.kind,
            });
        }
        for handler in panics
            .into_iter()
            .flatten()
            .filter_map(|role| checker.graph.role(role))
        {
            if !self.instances.ordinary.contains(&handler) {
                checker.demand_imported_declaration(handler, site)?;
                self.push_ordinary(&checker.typed, handler)?;
            }
        }
        Ok(symbol)
    }
}
