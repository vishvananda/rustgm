use super::{
    AdapterSource, Argument, BodyContext, BoundCall, CallTrait, CallableReceiver, CallableTarget,
    Checker, ClosureTarget, DefId, List, MethodSlots, Missing, NonZeroU32, ObjectInputs, Region,
    Result, Selection, Shape, Site, TypeId, Types, declarations, regions, store,
};

impl Selection {
    pub(super) fn consuming_method_target(
        &mut self,
        checker: &Checker<'_>,
        concrete: TypeId,
        symbol: DefId,
    ) -> Result<DefId> {
        let signature =
            if let Some(index) = symbol.index().checked_sub(checker.graph.definitions.len()) {
                self.instances.bodies[index].signature
            } else {
                let item = checker.typed.definitions[symbol.index()]
                    .ok_or(Missing("consuming method type"))?;
                let Shape::Item(_, signature, ..) = checker.typed.types.get(item) else {
                    return Err(Missing("consuming method signature").into());
                };
                signature
            };
        // The method identity distinguishes implementations for different
        // argument tuples even when their native signatures coincide.
        let (adapter, _) = self.intern_callable_target(
            signature,
            signature,
            None,
            CallableReceiver::Method {
                receiver: concrete,
                target: symbol,
            },
            None,
            AdapterSource::ObjectTable(List::EMPTY),
        )?;
        Ok(adapter)
    }

    pub(in crate::names::types::instances) fn select_object_call(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (instance, requester): (Option<usize>, DefId),
        mut subject: TypeId,
        call: &BoundCall,
    ) -> Result<()> {
        let specialize = |ty| instance.map_or(ty, |index| self.instances.bodies[index].ty(ty));
        let signature = specialize(call.signature);
        let borrow = call.borrow.map(specialize);
        let receiver = borrow.unwrap_or(subject);
        let types = &mut checker.typed.types;
        let mut kind = match borrow.map(|ty| types.get(ty)) {
            Some(Shape::Reference(true, ..)) => CallTrait::Mutable,
            Some(Shape::Reference(false, ..)) => CallTrait::Shared,
            _ => CallTrait::Once,
        };
        let mut layers = 0u32;
        loop {
            subject = types.callable_storage(subject);
            let Shape::Reference(mutable, _, referent) = types.get(subject) else {
                break;
            };
            let Some(forwarded) = kind.forwarded(mutable) else {
                return Err(checker.error(source, "cannot mutably borrow shared or static storage"));
            };
            kind = forwarded;
            subject = referent;
            layers += 1;
        }
        let Shape::Object(_, bounds) = types.get(subject) else {
            return Err(Missing("callable receiver object").into());
        };
        if borrow.is_none() && layers == 0 {
            return Err(checker.error(source, "cannot move a non-Copy value out of a reference"));
        }
        // A fat reference is passed by address. Its first outer reference
        // already points directly to the pair, just as the indirect ABI does.
        let layers = (layers + u32::from(borrow.is_some())).saturating_sub(2);
        let Some((runtime_key, slot)) =
            self.callable_object_slot(checker, source, bounds, kind, signature)?
        else {
            return Err(checker.error(source, declarations::traits::UNSATISFIED));
        };
        let types = &mut checker.typed.types;
        let Shape::Function { binders, .. } = types.get(signature) else {
            return Err(Missing("object call function").into());
        };
        let signature = super::super::super::body::closure::prepend_receiver(
            types, signature, receiver, binders,
        );
        let symbol = self.intern_virtual_method(runtime_key, slot, signature, Some(layers));
        self.record_call_adjustment(
            &mut checker.typed,
            (instance, requester),
            source,
            call.value,
            (signature, Some(symbol)),
        )?;
        Ok(())
    }

    fn callable_object_slot(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        bounds: List,
        kind: CallTrait,
        signature: TypeId,
    ) -> Result<Option<(List, u32)>> {
        let (role, name) = kind.source_method();
        let (method, source_callable) = if let Some(definition) = checker.graph.role(role) {
            let Some(method) = checker
                .graph
                .names
                .find(name)
                .and_then(|name| checker.typed.traits.method_names.get(&(definition, name)))
            else {
                return Ok(None);
            };
            (*method, true)
        } else if let Some(headers) = &checker.graph.call_traits {
            (headers.definitions[kind as usize], false)
        } else {
            return Ok(None);
        };
        let work = self.object_work.get_or_insert_with(Box::default);
        let types = &mut checker.typed.types;
        let runtime_key = types.intern_object_runtime_key(bounds, &mut work.regions);
        let slot = match work.method_slots(checker.graph, &checker.typed, runtime_key, method) {
            Some(MethodSlots::One(slot)) => Some(slot.index),
            Some(MethodSlots::Multiple(slots)) => {
                let types = &mut checker.typed.types;
                let mut regions = regions::substitute::Substituter::default();
                let expected = if source_callable {
                    let Shape::Function { parameters, .. } = types.get(signature) else {
                        return Err(Missing("source callable signature").into());
                    };
                    types.intern(Shape::Tuple(parameters))
                } else {
                    signature
                };
                let expected = erased_signature(&mut regions, types, expected);
                let mut selected = None;
                for slot in slots.iter() {
                    let inputs = types.object_bound_list(bounds)[slot.parent as usize]
                        .inputs()
                        .ok_or(Missing("object bound inputs"))?;
                    let [Argument::Type(candidate)] = types.arguments.get(inputs.arguments) else {
                        return Err(Missing("callable slot signature").into());
                    };
                    if erased_signature(&mut regions, types, candidate.resolved_type()?) == expected
                        && selected.replace(slot.index).is_some()
                    {
                        return Err(
                            checker.error(source, "multiple callable bounds apply to this value")
                        );
                    }
                }
                selected
            }
            None => None,
        };
        Ok(slot.map(|slot| (runtime_key, slot)))
    }

    fn forward_object_method(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (concrete, layers): (TypeId, u32),
        bounds: List,
        kind: CallTrait,
        inputs: ObjectInputs,
    ) -> Result<Option<DefId>> {
        let [Argument::Type(signature)] = checker.typed.types.arguments.get(inputs.arguments)
        else {
            return Err(Missing("callable object signature").into());
        };
        let signature = signature.resolved_type()?;
        let Some((key, slot)) =
            self.callable_object_slot(checker, source, bounds, kind, signature)?
        else {
            return Ok(None);
        };
        let types = &mut checker.typed.types;
        let Shape::Function { binders, .. } = types.get(signature) else {
            return Err(Missing("callable object function").into());
        };
        let signature = super::super::super::body::closure::prepend_receiver(
            types, signature, concrete, binders,
        );
        // The table's data pointer addresses the reference value.
        // Its innermost reference already has the fat pair layout.
        Ok(Some(self.intern_virtual_method(
            key,
            slot,
            signature,
            Some(layers - 1),
        )))
    }

    pub(super) fn callable_table_entry(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        concrete: TypeId,
        kind: CallTrait,
        inputs: ObjectInputs,
    ) -> Result<Option<DefId>> {
        let mut ty = concrete;
        let mut layers = 0;
        let mut forwarded = Some(kind);
        while let Shape::Reference(mutable, _, referent) = checker.typed.types.get(ty) {
            ty = referent;
            layers += 1;
            forwarded = forwarded.and_then(|kind| kind.forwarded(mutable));
        }
        // The conversion reveals the outer storage type. A borrowed
        // callable can still hide its closure under the receiver references.
        if matches!(checker.typed.types.get(ty), Shape::Opaque(..)) {
            ty = self.opaque_storage.reveal(
                checker,
                &mut self.terms,
                &mut self.trait_proof,
                source,
                ty,
            )?;
        }
        let mut receiver = CallableReceiver::Borrowed(layers);
        let (signature, callee, closure, regions) = match checker.typed.types.get(ty) {
            Shape::Item(def, signature, arguments, _) => {
                self.select_callable(checker, source, None, ty, def, arguments)?;
                (
                    signature,
                    Some(self.instances.symbols[&ty]),
                    None,
                    List::EMPTY,
                )
            }
            Shape::Function { .. } => (ty, None, None, List::EMPTY),
            Shape::Closure(id, signature, arguments, env) => {
                let actual = checker.typed.closure_kind(id)?;
                if env != store::UNIT && kind == CallTrait::Once {
                    if checker
                        .graph
                        .role(crate::names::source_bindings::Role::FnOnce)
                        .is_none()
                    {
                        return Ok(None);
                    }
                    if layers == 0
                        && actual != kind
                        && let Some(recipe) =
                            self.callable_storage_recipe(checker, source, ty, true)?
                    {
                        receiver = CallableReceiver::Owned {
                            environment: env,
                            recipe: Some(recipe),
                            erased: true,
                        };
                    }
                }
                let body = self.select_closure(checker, source, ty, id, arguments)?;
                if env != store::UNIT
                    && layers == 0
                    && (actual == kind
                        || kind == CallTrait::Once
                            && matches!(receiver, CallableReceiver::Borrowed(0)))
                {
                    self.reference_closure(checker.graph, body);
                    return Ok(Some(body));
                }
                let regions = if env == store::UNIT {
                    List::EMPTY
                } else {
                    self.object_closure_regions(&mut checker.typed, ty)
                };
                if regions == List::EMPTY {
                    self.reference_closure(checker.graph, body);
                }
                (
                    signature,
                    Some(body),
                    (env != store::UNIT).then_some(kind),
                    regions,
                )
            }
            Shape::Object(_, bounds) if layers != 0 => {
                let Some(kind) = forwarded else {
                    return Ok(None);
                };
                return self.forward_object_method(
                    checker,
                    source,
                    (concrete, layers),
                    bounds,
                    kind,
                    inputs,
                );
            }
            _ => {
                return Err(
                    checker.error(source, "callable object requires executable target storage")
                );
            }
        };
        let (adapter, new) = self.intern_callable_target(
            ty,
            signature,
            callee,
            receiver,
            closure,
            AdapterSource::ObjectTable(regions),
        )?;
        if new {
            self.forward_callable_target(checker, source, adapter, ty, regions)?;
        }
        Ok(Some(adapter))
    }

    pub(in crate::names::types::instances) fn intern_callable_target(
        &mut self,
        ty: TypeId,
        signature: TypeId,
        callee: Option<DefId>,
        receiver: CallableReceiver,
        closure: Option<CallTrait>,
        source: AdapterSource,
    ) -> Result<(DefId, bool)> {
        let (regions, open_body_first) = match source {
            AdapterSource::BoundCall {
                regions,
                open_body_first,
            } => (regions, open_body_first),
            AdapterSource::ObjectTable(regions) => (regions, true),
        };
        let active = self.work.last().filter(|_| open_body_first).map(|frame| {
            frame
                .instance
                .map_or(frame.def, |index| self.instances.bodies[index].symbol)
        });
        let work = self.object_work.get_or_insert_with(Box::default);
        let objects = self.instances.objects.get_or_insert_with(Box::default);
        // Each conversion has already proved its own lifetimes. The key
        // retains the receiver representation and its opened lifetime slots.
        let key = (ty, receiver, closure, regions);
        let entry = match work.targets.entry(key) {
            std::collections::hash_map::Entry::Occupied(existing) => {
                return Ok((*existing.get(), false));
            }
            std::collections::hash_map::Entry::Vacant(entry) => entry,
        };
        let index = objects.targets.len();
        let symbol = CallableTarget::symbol(index);
        let closure = if let Some(kind) = closure {
            let ordinal = if let Some(body) = callee
                .filter(|body| active == Some(*body) || work.targets_after_body.contains_key(body))
            {
                // Discover the body's dependencies before numbering
                // the forwarding adapter and its opened target.
                work.targets_after_body.entry(body).or_default().push(index);
                None
            } else {
                self.next_instance_ordinal += 1;
                NonZeroU32::new(u32::try_from(self.next_instance_ordinal)?)
            };
            Some(ClosureTarget { kind, ordinal })
        } else {
            None
        };
        objects.targets.push(CallableTarget {
            signature,
            callee,
            receiver,
            closure,
        });
        entry.insert(symbol);
        Ok((symbol, true))
    }

    pub(in crate::names::types::instances) fn forward_callable_target(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        adapter: DefId,
        closure: TypeId,
        regions: List,
    ) -> Result<()> {
        if regions == List::EMPTY {
            return Ok(());
        }
        let objects = self
            .instances
            .objects
            .as_mut()
            .ok_or(Missing("trait objects"))?;
        let index = CallableTarget::index(adapter, objects.targets.len())
            .ok_or(Missing("callable target index"))?;
        if objects.targets[index]
            .closure
            .as_ref()
            .ok_or(Missing("closure state"))?
            .ordinal
            .is_none()
        {
            self.object_work
                .as_mut()
                .ok_or(Missing("trait object work queue"))?
                .forward_after_body
                .entry(adapter)
                .or_insert((source, closure, regions));
            return Ok(());
        }
        let Shape::Closure(id, _, arguments, _) = checker.typed.types.get(closure) else {
            return Err(Missing("forwarded closure").into());
        };
        let body = objects.targets[index].callee.ok_or(Missing("callee"))?;
        let canonical = body.index() - checker.graph.definitions.len();
        // The slot list identifies the executable opening. The body still
        // uses its source region contract, including its own late binders.
        let callee = self.select(
            checker,
            source,
            (id.symbol(), arguments, regions),
            BodyContext::Forwarded(canonical),
        )?;
        self.instances
            .objects
            .as_mut()
            .ok_or(Missing("trait objects"))?
            .targets[index]
            .callee = Some(callee);
        Ok(())
    }

    pub(in crate::names::types::instances) fn complete_callable_targets(
        &mut self,
        checker: &mut Checker<'_>,
        body: DefId,
    ) -> Result<()> {
        let Some(work) = self
            .object_work
            .as_mut()
            .filter(|work| !work.targets_after_body.is_empty())
        else {
            return Ok(());
        };
        let Some(pending) = work.targets_after_body.remove(&body) else {
            return Ok(());
        };
        for index in pending {
            self.next_instance_ordinal += 1;
            self.instances
                .objects
                .as_mut()
                .ok_or(Missing("trait objects"))?
                .targets[index]
                .closure
                .as_mut()
                .ok_or(Missing("closure state"))?
                .ordinal = NonZeroU32::new(u32::try_from(self.next_instance_ordinal)?);
            let adapter = CallableTarget::symbol(index);
            if let Some((source, closure, regions)) = self
                .object_work
                .as_mut()
                .ok_or(Missing("trait object work queue"))?
                .forward_after_body
                .remove(&adapter)
            {
                self.forward_callable_target(checker, source, adapter, closure, regions)?;
            }
        }
        Ok(())
    }
}

fn erased_signature(
    work: &mut regions::substitute::Substituter,
    types: &mut Types,
    signature: TypeId,
) -> TypeId {
    work.reset();
    work.with_erased_callable_binders(|work| {
        work.rewrite(types, signature, 0, &|_, _| Region::Erased)
    })
}
