use super::Slot;
use super::aggregates::Address;
use super::model::Inst;
use super::{
    BlockId, Body, BodyCrate, Builder, Callee, Cast, DefId, End, HashMap, Instruction, Lower,
    Memory, Operand, Place, Procedure, Rvalue, Shape, SignatureId, Symbol, Ty, TypeId, VecDeque,
};
use crate::names::types::ir::lowir::LowerResult;
use crate::names::types::{
    instances::object::{CallableReceiver, CallableTarget, ObjectTable, VirtualMethod},
    ir::RecipeId,
    store::List,
};
use crate::source::Missing;
use crate::source::output_index;
use std::collections::hash_map::Entry;

pub(super) struct Vtable {
    pub(super) size: u64,
    pub(super) align: u32,
    pub(super) recipe: Option<RecipeId>,
    pub(super) methods: Box<[Option<DefId>]>,
    pub(super) upcasts: Vec<u32>,
}

#[derive(Default)]
pub(super) struct Vtables {
    ids: HashMap<(TypeId, List), u32>,
    sources: Vec<(TypeId, List)>,
    roots: Vec<(u32, u32)>,
    direct: crate::fasthash::HashSet<u32>,
    upcasts: HashMap<List, Vec<List>>,
    upcast_slots: HashMap<(List, List), u32>,
    visited_by_shape: HashMap<List, Vec<TypeId>>,
    pending: VecDeque<(TypeId, List)>,
}

impl Vtables {
    fn reserve(&mut self, concrete: TypeId, bounds: List) -> LowerResult<u32> {
        let key = (concrete, bounds);
        Ok(match self.ids.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let index = output_index(self.sources.len())?;
                self.sources.push(key);
                self.pending.push_back(key);
                entry.insert(index);
                index
            }
        })
    }

    fn numbers(&self) -> LowerResult<Vec<u32>> {
        let mut numbers = vec![u32::MAX; self.sources.len()];
        let mut next = output_index(self.roots.len())?;
        for (number, &(root, _)) in (0..next).zip(&self.roots) {
            numbers[root as usize] = number;
        }
        let mut work: Vec<_> = self.roots.iter().map(|&(id, _)| id).collect();
        let mut visited = vec![false; self.sources.len()];
        while let Some(id) = work.pop() {
            if std::mem::replace(&mut visited[id as usize], true) {
                continue;
            }
            if numbers[id as usize] == u32::MAX {
                numbers[id as usize] = next;
                next += 1;
            }
            let (concrete, source) = self.sources[id as usize];
            work.extend(
                self.upcasts
                    .get(&source)
                    .into_iter()
                    .flatten()
                    .map(|&target| self.ids[&(concrete, target)]),
            );
        }
        Ok(numbers)
    }
}

impl BodyCrate {
    pub(in crate::names::types) fn install_object_instances(
        &mut self,
        objects: Option<Box<crate::names::types::instances::object::Objects>>,
    ) -> LowerResult<()> {
        if self.types.portable_objects
            && let Some(objects) = &objects
        {
            for (&(_, bounds), table) in &objects.tables {
                self.object_methods
                    .entry(bounds)
                    .or_insert(output_index(table.methods.len())?);
            }
        }
        self.object_instances = objects;
        Ok(())
    }

    pub(super) fn pointer_target(&self, ty: TypeId) -> Option<TypeId> {
        match self.types.get(ty) {
            Shape::Pointer(_, target) | Shape::Reference(_, _, target) => Some(target),
            _ => None,
        }
    }

    pub(super) fn object_tail(&self, ty: TypeId) -> Option<(TypeId, List)> {
        if !self.types.has_object_types() || self.types.sized(ty) {
            return None;
        }
        let tail = self.aggregates.terminal_storage(&self.types, ty)?;
        if let Shape::Object(_, bounds) = self.types.get(tail) {
            return Some((tail, self.types.object_runtime_key(bounds)));
        }
        None
    }

    pub(super) fn unsupported_object_conversion(
        &self,
        body: &Body,
        order: &[BlockId],
    ) -> LowerResult<Option<super::super::Site>> {
        let model = &self.model;
        let place_type = |place| -> LowerResult<_> {
            Ok(match place {
                Place::Local(id) => model.locals(body)[id.index()].ty,
                Place::Temporary(id) => model.value(body, id).ty,
                Place::Projection(id) => model.projection(body, id).ty,
                Place::Static(def) => {
                    self.data
                        .as_ref()
                        .ok_or(Missing("static object data"))?
                        .named(def)?
                        .value
                        .ty
                }
            })
        };
        for &block in order {
            for statement in model.statements(&model.blocks(body)[block.index()]) {
                let Instruction::Eval(id) = statement.kind else {
                    continue;
                };
                let value = model.value(body, id);
                let Some(target) = self.pointer_target(value.ty) else {
                    continue;
                };
                let Some((_, to)) = self.object_tail(target) else {
                    continue;
                };
                let from = match value.kind {
                    Rvalue::Borrow(place, _) => place_type(place)?,
                    Rvalue::Cast(Cast::RawPointer | Cast::ReferenceUnsize, operand) => {
                        let pointee = self
                            .pointer_target(model.value(body, operand).ty)
                            .ok_or(Missing("object cast pointee"))?;
                        // The cast already carries this table, even when a
                        // transparent wrapper changes the nominal pointee.
                        if self
                            .object_tail(pointee)
                            .is_some_and(|(_, bounds)| bounds == to)
                        {
                            continue;
                        }
                        pointee
                    }
                    _ => continue,
                };
                let Some(from_tail) =
                    self.aggregates
                        .object_storage_source(&self.types, from, target)
                else {
                    return Ok(Some(body.source.child(statement.source)));
                };
                let unavailable = self.object_tail(from_tail).is_none()
                    && (self.types.storage_needs_drop(from_tail) || self.method_count(to) != 0)
                    && self
                        .object_table(self.types.object_runtime_concrete(from_tail), to)
                        .is_none();
                if unavailable {
                    return Ok(Some(body.source.child(statement.source)));
                }
            }
        }
        Ok(None)
    }

    fn method_count(&self, bounds: List) -> u32 {
        self.object_methods.get(&bounds).copied().unwrap_or(0)
    }

    fn object_table(&self, concrete: TypeId, bounds: List) -> Option<&ObjectTable> {
        self.object_instances
            .as_ref()?
            .tables
            .get(&(concrete, bounds))
    }

    pub(super) fn virtual_method(&self, symbol: DefId) -> Option<VirtualMethod> {
        let methods = &self.object_instances.as_ref()?.methods;
        Some(methods[VirtualMethod::index(symbol, methods.len())?])
    }

    pub(super) fn callable_target(&self, symbol: DefId) -> Option<&CallableTarget> {
        let targets = &self.object_instances.as_ref()?.targets;
        targets.get(CallableTarget::index(symbol, targets.len())?)
    }
}

impl Lower<'_> {
    pub(super) fn reserve_vtable(
        &mut self,
        concrete: TypeId,
        bounds: List,
        in_data: bool,
    ) -> LowerResult<u32> {
        let concrete = self.source.types.object_runtime_concrete(concrete);
        let tables = self.vtables.get_or_insert_with(Box::default);
        let index = tables.reserve(concrete, bounds)?;
        if tables.direct.insert(index) {
            tables
                .roots
                .push((index, output_index(self.program.constants.len())?));
            if in_data && let Some(table) = self.source.object_table(concrete, bounds) {
                // A constant's callable entries are demanded when its
                // metadata relocation is visited, before later data items.
                for &method in table.methods.iter().flatten() {
                    if self.source.callable_target(method).is_some() {
                        self.demand_rust(method)?;
                    }
                }
            }
        }
        Ok(index)
    }

    pub(super) fn object_metadata(
        &mut self,
        from: TypeId,
        target: TypeId,
        to: List,
        previous: Option<Operand>,
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        let source = self
            .source
            .aggregates
            .object_storage_source(&self.source.types, from, target)
            .ok_or(Missing("object storage source"))?;
        if let Shape::Object(_, bounds) = self.source.types.get(source) {
            let bounds = self.source.types.object_runtime_key(bounds);
            let previous = previous.ok_or(Missing("previous virtual table entry"))?;
            if bounds == to {
                return Ok(previous);
            }
            if self.source.types.portable_objects {
                let types = &self.source.types;
                if self.source.method_count(to) == 0
                    || types.object_bound_list(bounds).first()
                        == types.object_bound_list(to).first()
                {
                    return Ok(previous);
                }
                let Some(slot) = types.object_upcast_slot(bounds, to) else {
                    self.program.missing_object_metadata = true;
                    return Ok(previous);
                };
                let offset = 24 + u64::from(self.source.method_count(bounds) + slot) * 8;
                let address = Address {
                    memory: Memory::Pointer(previous),
                    align: 8,
                    metadata: None,
                };
                let field = address.offset(build, offset);
                return Ok(build.load_memory(Ty::Ptr, field.memory));
            }
            let tables = self.vtables.get_or_insert_with(Box::default);
            let slot = match tables.upcast_slots.entry((bounds, to)) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    let targets = tables.upcasts.entry(bounds).or_default();
                    let slot = output_index(targets.len())?;
                    targets.push(to);
                    entry.insert(slot);
                    // Pending tables will visit this edge when dequeued.
                    if let Some(sources) = tables.visited_by_shape.get(&bounds) {
                        for index in 0..sources.len() {
                            let concrete = tables.visited_by_shape[&bounds][index];
                            tables.reserve(concrete, to)?;
                        }
                    }
                    slot
                }
            };
            let address = Address {
                memory: Memory::Pointer(previous),
                align: 8,
                metadata: None,
            };
            let field = address.offset(
                build,
                24 + u64::from(self.source.method_count(bounds) + slot) * 8,
            );
            return Ok(build.load_memory(Ty::Ptr, field.memory));
        }
        let table = self.reserve_vtable(source, to, false)?;
        Ok(build.vtable_address(table))
    }

    pub(super) fn demand_table_dependencies(&mut self) -> LowerResult<()> {
        let Some(mut tables) = self.vtables.take() else {
            return Ok(());
        };
        while let Some((concrete, source)) = tables.pending.pop_front() {
            tables
                .visited_by_shape
                .entry(source)
                .or_default()
                .push(concrete);
            if self.source.types.portable_objects
                && let Some(targets) = self
                    .source
                    .object_instances
                    .as_ref()
                    .and_then(|objects| objects.upcast_views.as_ref()?.get(&source))
            {
                tables
                    .upcasts
                    .entry(source)
                    .or_insert_with(|| targets.iter().map(|&(_, key)| key).collect());
            }
            let count = tables.upcasts.get(&source).map_or(0, Vec::len);
            for index in 0..count {
                let target = tables.upcasts[&source][index];
                tables.reserve(concrete, target)?;
            }
            if let Some(table) = self.source.object_table(concrete, source) {
                if let Some(recipe) = table.recipe {
                    self.demand_drop(recipe);
                }
                let mut callable = false;
                for &method in table.methods.iter().flatten() {
                    self.addressable_callable(method)?;
                    callable |= self.source.callable_target(method).is_some();
                }
                if callable && !self.demands.is_empty() {
                    break;
                }
            }
        }
        self.vtables = Some(tables);
        Ok(())
    }

    pub(super) fn finish_vtables(&mut self) -> LowerResult<()> {
        let Some(tables) = self.vtables.take() else {
            return Ok(());
        };
        self.program.vtable_numbers = tables.numbers()?;
        let constants = output_index(self.program.constants.len())?;
        let mut positions = tables
            .roots
            .iter()
            .map(|&(_, position)| position)
            .peekable();
        if positions.peek().is_some_and(|&first| first < constants) {
            let mut tables_before = 0;
            self.program.data_numbers = (0..constants)
                .map(|index| {
                    while positions.next_if(|&position| position <= index).is_some() {
                        tables_before += 1;
                    }
                    index + tables_before
                })
                .collect();
        }
        // Only source addresses place tables among the data objects. Upcast
        // edges reserve relocation targets, which are emitted after that data
        // unless another source address demands the same table directly.
        self.program.vtable_roots = tables.roots;
        for (concrete, source) in tables.sources {
            let table = self.source.object_table(concrete, source);
            let storage = table.map_or(concrete, |table| table.concrete);
            let layout = self.layouts.object_concrete(&self.source.types, storage);
            let methods = table.map_or(&[][..], |table| table.methods.as_ref());
            let recipe = table.and_then(|table| table.recipe);
            if layout.is_none()
                || methods.len() != self.source.method_count(source) as usize
                || self.source.types.storage_needs_drop(storage) && recipe.is_none()
            {
                self.program.missing_object_metadata = true;
                return Ok(());
            }
            let layout = layout.ok_or(Missing("virtual table layout"))?;
            let upcasts = tables
                .upcasts
                .get(&source)
                .into_iter()
                .flatten()
                .map(|&target| tables.ids[&(concrete, target)])
                .collect();
            self.program.vtables.push(Vtable {
                size: layout.size,
                align: layout.align(),
                recipe,
                methods: methods
                    .iter()
                    .map(|&method| {
                        method.map(|def| {
                            let def = self.address_owner(def);
                            let target = self.exact_aliases.get(&def).copied().unwrap_or(def);
                            self.caller_shims
                                .as_ref()
                                .and_then(|shims| shims.symbols.get(&target))
                                .copied()
                                .unwrap_or(target)
                        })
                    })
                    .collect(),
                upcasts,
            });
        }
        Ok(())
    }

    pub(super) fn virtual_procedure(
        &mut self,
        symbol: DefId,
        method: VirtualMethod,
    ) -> LowerResult<Procedure> {
        if method.callable_layers.is_some() {
            let next = output_index(self.program.callable_virtual_names.len())?;
            self.program.callable_virtual_names.insert(symbol, next);
        } else {
            let next = output_index(self.virtual_shapes.len())?;
            let shape = *self.virtual_shapes.entry(method.bounds).or_insert(next);
            self.program
                .virtual_names
                .insert(symbol, (shape, method.slot));
        }
        let signature = self.signature(method.signature)?;
        let Shape::Function {
            parameters, result, ..
        } = self.source.types.get(method.signature)
        else {
            unreachable!()
        };
        let receiver = u32::from(self.indirect(result));
        let receiver_type = self.source.types.lists.get(parameters)[0];
        let by_value = matches!(self.source.types.get(receiver_type), Shape::Object(..));
        // A pointer struct such as `Box<Self>` keeps only its data pointer
        // for the concrete method. Unless the struct is a transparent
        // pointer, the method takes that thin struct by address.
        let thin_struct = method.callable_layers.is_none()
            && matches!(self.source.types.get(receiver_type), Shape::Aggregate(..))
            && !self
                .layouts
                .wide_transparent_pointers
                .contains(&receiver_type);
        let abi = &self.program.signatures[signature.index()];
        let arity = output_index(abi.params.len())?;
        let (result, never) = (abi.result, abi.never);
        let mut build = Builder::new(1);
        let wide_receiver = !by_value && self.program.params(abi)[receiver as usize] == Ty::I128;
        let (data, table, target_signature) = if by_value {
            // An unsized value already supplies its address and vtable as
            // separate arguments. Only the address passes to the slot.
            let mut parameters = std::mem::take(&mut self.parameter_types);
            parameters.extend(
                self.program.parameters[abi.params.start as usize..abi.params.end as usize]
                    .iter()
                    .copied()
                    .enumerate()
                    .filter_map(|(index, ty)| (index != receiver as usize + 1).then_some(ty)),
            );
            let target = self
                .program
                .signature(parameters.drain(..), result, never)?;
            self.parameter_types = parameters;
            (
                Operand::parameter(receiver),
                Operand::parameter(receiver + 1),
                target,
            )
        } else if wide_receiver {
            let mut parameters = std::mem::take(&mut self.parameter_types);
            parameters.extend_from_slice(
                &self.program.parameters[abi.params.start as usize..abi.params.end as usize],
            );
            parameters[receiver as usize] = Ty::Ptr;
            let target = self
                .program
                .signature(parameters.drain(..), result, never)?;
            self.program
                .copy_signature_facts(signature, target, Some(receiver), None);
            self.parameter_types = parameters;
            let slot = build.object(16, 8);
            build.store(Ty::I128, Operand::parameter(receiver), slot);
            let data = build.load(Ty::Ptr, slot);
            let metadata = Address::slot(slot, 8).offset(&mut build, 8);
            let table = build.load_memory(Ty::Ptr, metadata.memory);
            (data, table, target)
        } else {
            let mut object = Operand::parameter(receiver);
            // The innermost reference is the pair. Its first outer
            // reference, or the indirect ABI, already addresses that pair.
            for _ in 2..method.callable_layers.unwrap_or(0) {
                object = build.load_memory(Ty::Ptr, Memory::Pointer(object));
            }
            let mut data = build.load_memory(Ty::Ptr, Memory::Pointer(object));
            let offset = build.int(8);
            let metadata = build.byte_index(object, offset);
            let table = build.load_memory(Ty::Ptr, Memory::Pointer(metadata));
            if thin_struct {
                let thin = build.object(8, 8);
                build.store(Ty::Ptr, data, thin);
                data = build.memory_address(Memory::Slot(thin));
            }
            (data, table, signature)
        };
        let offset = build.int((24 + u64::from(method.slot) * 8).into());
        let slot = build.byte_index(table, offset);
        let target = build.load_memory(Ty::Ptr, Memory::Pointer(slot));
        let args = (0..arity)
            .filter(|&index| !by_value || index != receiver + 1)
            .map(|index| {
                if index == receiver {
                    data
                } else {
                    Operand::parameter(index)
                }
            });
        let result = build.call(Callee::Indirect(target), target_signature, result, args);
        build.end(if never {
            End::Unreachable
        } else {
            End::Return(result)
        });
        Ok(Procedure {
            symbol: Symbol::Rust(symbol),
            signature,
            body: Some(build.body),
        })
    }

    pub(super) fn callable_target_procedure(
        &mut self,
        symbol: DefId,
        target: &CallableTarget,
    ) -> LowerResult<Procedure> {
        let inner = self.signature(target.signature)?;
        let Shape::Function { result, .. } = self.source.types.get(target.signature) else {
            unreachable!()
        };
        let receiver = u32::from(self.indirect(result));
        let abi = &self.program.signatures[inner.index()];
        let arity = output_index(abi.params.len())?;
        let result = abi.result;
        let never = abi.never;
        if let CallableReceiver::Method {
            receiver: concrete,
            target,
        } = target.receiver
        {
            return self.consuming_method_procedure(symbol, target, concrete, inner, receiver);
        }
        let mut params =
            self.program.parameters[abi.params.start as usize..abi.params.end as usize].to_vec();
        params.insert(receiver as usize, Ty::Ptr);
        let body_signature = self.program.signature(params, result, never)?;
        self.program
            .copy_signature_facts(inner, body_signature, Some(receiver), Some(receiver));
        let owned = match target.receiver {
            CallableReceiver::Owned { environment, .. } => Some(
                self.layouts
                    .get(environment)
                    .ok_or(Missing("native type layout"))?,
            ),
            CallableReceiver::Borrowed(_) | CallableReceiver::ByValueFunction => None,
            CallableReceiver::DirectOwned(_) | CallableReceiver::Method { .. } => unreachable!(),
        };
        let passes_receiver = owned.is_none_or(|layout| layout.size != 0)
            || matches!(
                target.receiver,
                CallableReceiver::Owned { erased: true, .. }
            );
        let signature = if passes_receiver {
            body_signature
        } else {
            inner
        };
        let mut build = Builder::new(1);
        if let Some(closure) = &target.closure {
            let ordinal = self.source.callable_adapter_base
                + closure
                    .ordinal
                    .ok_or(Missing("callable closure ordinal"))?
                    .get() as usize
                - 1;
            self.program
                .callable_closure_names
                .insert(symbol, (closure.kind.name(), ordinal));
            self.callable_closure_body(
                target,
                body_signature,
                receiver,
                (owned, passes_receiver),
                &mut build,
            )?;
        } else {
            let next = output_index(self.program.callable_target_names.len())?;
            self.program.callable_target_names.insert(symbol, next);
            let callee = if let Some(def) = target.callee {
                let raw = self.demand_rust(self.address_owner(def))?;
                self.record_import_untracked_signature(raw, inner)?;
                let def = self.addressable_callable(def)?;
                Callee::Direct(Symbol::Rust(def))
            } else {
                let mut pointer = Operand::parameter(receiver);
                match target.receiver {
                    CallableReceiver::ByValueFunction => {}
                    CallableReceiver::Borrowed(layers) => {
                        for _ in 0..=layers {
                            pointer = build.load_memory(Ty::Ptr, Memory::Pointer(pointer));
                        }
                    }
                    _ => unreachable!(),
                }
                Callee::Indirect(pointer)
            };
            let args = (0..=arity)
                .filter(|&index| index != receiver)
                .map(Operand::parameter);
            let result = build.call(callee, inner, result, args);
            build.end(if never {
                End::Unreachable
            } else {
                End::Return(result)
            });
        }
        Ok(Procedure {
            symbol: Symbol::Rust(symbol),
            signature,
            body: Some(build.body),
        })
    }

    fn consuming_method_procedure(
        &mut self,
        symbol: DefId,
        target: DefId,
        concrete: TypeId,
        inner: SignatureId,
        receiver: u32,
    ) -> LowerResult<Procedure> {
        let next = output_index(self.program.callable_target_names.len())?;
        self.program.callable_target_names.insert(symbol, next);
        let abi = &self.program.signatures[inner.index()];
        let (result, never) = (abi.result, abi.never);
        let receiver_abi = self.abi_type(concrete);
        let mut parameters = std::mem::take(&mut self.parameter_types);
        parameters.extend_from_slice(
            &self.program.parameters[abi.params.start as usize..abi.params.end as usize],
        );
        if receiver_abi == Ty::Void {
            parameters.insert(receiver as usize, Ty::Ptr);
        } else {
            parameters[receiver as usize] = Ty::Ptr;
        }
        let arity = output_index(parameters.len())?;
        let signature = self
            .program
            .signature(parameters.drain(..), result, never)?;
        self.program.copy_signature_facts(
            inner,
            signature,
            Some(receiver),
            (receiver_abi == Ty::Void).then_some(receiver),
        );
        self.parameter_types = parameters;
        let mut build = Builder::new(1);
        let data = Operand::parameter(receiver);
        let value = if receiver_abi == Ty::Void {
            None
        } else if self.indirect(concrete) {
            Some(data)
        } else {
            Some(self.abi_load_memory(
                &mut build,
                concrete,
                receiver_abi,
                Memory::Pointer(data),
                self.slot_alignment(concrete),
            ))
        };
        let args = (0..arity).filter_map(|index| {
            if index == receiver {
                value
            } else {
                Some(Operand::parameter(index))
            }
        });
        let raw = self.demand_rust(self.address_owner(target))?;
        self.record_import_untracked_signature(raw, inner)?;
        let target = self.addressable_callable(target)?;
        let target = Callee::Direct(Symbol::Rust(target));
        let value = build.call(target, inner, result, args);
        build.end(if never {
            End::Unreachable
        } else {
            End::Return(value)
        });
        Ok(Procedure {
            symbol: Symbol::Rust(symbol),
            signature,
            body: Some(build.body),
        })
    }

    fn callable_closure_body(
        &mut self,
        target: &CallableTarget,
        signature: SignatureId,
        receiver: u32,
        (owned, passes_receiver): (Option<crate::names::types::layout::Layout>, bool),
        build: &mut Builder,
    ) -> LowerResult<()> {
        enum Argument {
            Object(Slot),
            Scalar(Operand),
        }
        let def = self.demand_rust(target.callee.ok_or(Missing("callable target"))?)?;
        self.record_import_signature(def, signature, None)?;
        let Shape::Function {
            parameters, result, ..
        } = self.source.types.get(target.signature)
        else {
            unreachable!()
        };
        let erased = matches!(
            target.receiver,
            CallableReceiver::Owned { erased: true, .. }
        );
        let forward = self.program.hosted();
        let receiver_address = if erased || forward && owned.is_some_and(|layout| layout.size != 0)
        {
            // The consuming virtual call owns the pointee until it returns.
            // The caller retains the allocation and frees it afterwards.
            Address {
                memory: Memory::Pointer(Operand::parameter(receiver)),
                align: owned.ok_or(Missing("owned receiver"))?.align(),
                metadata: None,
            }
        } else if let Some(layout) = owned {
            let slot = build.object(layout.size.max(u64::from(layout.align())), layout.align());
            if layout.size != 0 {
                build.copy_object(
                    layout.size,
                    layout.align(),
                    Memory::Pointer(Operand::parameter(receiver)),
                    Memory::Slot(slot),
                );
            }
            Address::slot(slot, layout.align())
        } else {
            let slot = build.slot(Ty::Ptr);
            build.store(Ty::Ptr, Operand::parameter(receiver), slot);
            Address::slot(slot, 8)
        };
        let first_argument = receiver + u32::from(passes_receiver);
        let mut locals = Vec::new();
        let mut args = Vec::new();
        for &ty in self.source.types.lists.get(parameters) {
            if forward {
                if self.abi_type(ty) != Ty::Void {
                    args.push(Argument::Scalar(Operand::parameter(
                        first_argument + output_index(args.len())?,
                    )));
                }
                continue;
            }
            let abi = self.abi_type(ty);
            if abi == Ty::Void {
                continue;
            }
            let index = first_argument + output_index(locals.len())?;
            let layout = self.object_layout(ty).filter(|_| self.indirect(ty));
            let slot = if let Some(layout) = layout {
                let slot = build.object(layout.size, layout.align());
                build.copy_object(
                    layout.size,
                    layout.align(),
                    Memory::Pointer(Operand::parameter(index)),
                    Memory::Slot(slot),
                );
                slot
            } else {
                let slot = build.slot(abi);
                build.store(abi, Operand::parameter(index), slot);
                slot
            };
            locals.push((abi, layout, slot));
        }
        let data = match target.receiver {
            CallableReceiver::Owned { .. } => build.memory_address(receiver_address.memory),
            CallableReceiver::Borrowed(layers) => {
                let mut data = build.load_memory(Ty::Ptr, receiver_address.memory);
                for _ in 0..layers {
                    data = build.load_memory(Ty::Ptr, Memory::Pointer(data));
                }
                data
            }
            CallableReceiver::DirectOwned(_)
            | CallableReceiver::ByValueFunction
            | CallableReceiver::Method { .. } => unreachable!(),
        };
        args.reserve(locals.len());
        for (abi, layout, slot) in locals {
            let value = if let Some(layout) = layout {
                let copy = build.object(layout.size, layout.align());
                build.copy_object(
                    layout.size,
                    layout.align(),
                    Memory::Slot(slot),
                    Memory::Slot(copy),
                );
                // Take the argument addresses after allocating the result.
                args.push(Argument::Object(copy));
                continue;
            } else {
                build.load(abi, slot)
            };
            args.push(Argument::Scalar(value));
        }
        let output = self
            .object_layout(result)
            .filter(|_| !forward && self.indirect(result))
            .map(|layout| {
                let slot = build.object(layout.size, layout.align());
                (layout, slot, build.memory_address(Memory::Slot(slot)))
            });
        let result_ty = self.program.signatures[signature.index()].result;
        let result_address = if forward && self.indirect(result) {
            Some(Operand::parameter(0))
        } else {
            output.map(|(_, _, address)| address)
        };
        let operands = result_address
            .into_iter()
            .chain(std::iter::once(data))
            .chain(args.into_iter().map(|argument| match argument {
                Argument::Scalar(value) => value,
                Argument::Object(slot) => build.memory_address(Memory::Slot(slot)),
            }))
            .collect::<Vec<_>>();
        // An FnOnce adapter owns the environment even though the Fn or
        // FnMut body only borrows it. Drop it on either exit from that body.
        let recipe = match target.receiver {
            CallableReceiver::Owned { recipe, .. } => recipe,
            _ => None,
        };
        let cleanup = recipe.filter(|_| self.unwind).map(|recipe| {
            let landing = build.allocate_block();
            build.body.insts.push(Inst::EhCleanup(landing));
            (landing, recipe)
        });
        let value = build.call(
            Callee::Direct(Symbol::Rust(def)),
            signature,
            result_ty,
            operands,
        );
        if cleanup.is_some() {
            build.end_unwind_region();
        }
        if result != super::NEVER
            && let Some(recipe) = recipe
        {
            self.call_drop(build, recipe, receiver_address)?;
        }
        if let Some((layout, slot, _)) = output {
            build.copy_object(
                layout.size,
                layout.align(),
                Memory::Slot(slot),
                Memory::Pointer(Operand::parameter(0)),
            );
        }
        build.end(if result == super::NEVER {
            End::Unreachable
        } else {
            End::Return(value)
        });
        if let Some((landing, recipe)) = cleanup {
            build.current = landing;
            let exception = build.exception();
            build.end_unwind_region();
            let stop = build.allocate_block();
            build.body.insts.push(Inst::EhTry(stop));
            self.call_drop(build, recipe, receiver_address)?;
            build.end_unwind_region();
            self.resume_unwind(build, exception)?;
            build.end(End::Unreachable);
            build.current = stop;
            build.exception_for_termination();
            self.terminate_unwind(build, true)?;
            build.end(End::Unreachable);
        }
        Ok(())
    }

    pub(super) fn dynamic_tail_address(
        &self,
        address: Address,
        target: TypeId,
        prefix: u64,
        build: &mut Builder,
    ) -> LowerResult<Address> {
        if prefix == 0 {
            return Ok(address);
        }
        let mut alignment = Self::vtable_layout_word(
            address.metadata.ok_or(Missing("dynamic tail metadata"))?,
            false,
            build,
        );
        if let Some(minimum) = self
            .layouts
            .unsized_alignment(target)
            .filter(|&align| align > 1)
        {
            alignment = super::value_layout::alignment_bound(alignment, minimum, false, build);
        }
        let prefix = build.int(prefix.into());
        let offset = super::value_layout::round_layout(prefix, alignment, build);
        let pointer = build.memory_address(address.memory);
        Ok(Address {
            memory: Memory::Pointer(build.byte_index(pointer, offset)),
            ..address
        })
    }

    pub(super) fn vtable_layout_word(table: Operand, size: bool, build: &mut Builder) -> Operand {
        let table = Address {
            memory: Memory::Pointer(table),
            align: 8,
            metadata: None,
        };
        let field = table.offset(build, if size { 8 } else { 16 });
        build.load_memory(Ty::I64, field.memory)
    }
}
