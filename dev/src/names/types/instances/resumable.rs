use super::{
    BodyUse, Checker, DefId, Instance, InstanceSubstitution, List, Result, Selection, Shape, Site,
    Substitution, TypeId, Work, dependencies, object,
};

impl Selection {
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
            let frame = self.opaque_storage.reveal(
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
                }
            }
        }
        Ok(())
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
