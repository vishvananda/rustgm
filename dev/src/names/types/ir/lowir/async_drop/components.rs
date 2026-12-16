use super::{
    Address, AsyncDropBody, BlockId, Builder, Cmp, DefId, End, Inst, Lower, Memory, Operand,
    RecipeId, Shape, Slot, Ty, TypeId, model,
};
use crate::names::types::instances::{
    AsyncDropComponents, Component, ComponentPlace, ComponentsKind,
};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;

struct Sequence {
    base: Address,
    root: Address,
    state: Address,
    poll: TypeId,
    output: Address,
    ready: u32,
    context: Operand,
    storage: TypeId,
    returned: BlockId,
    finish: BlockId,
    landing: Option<BlockId>,
    actions: Vec<Action>,
}

struct Action {
    state: u32,
    resume: Option<BlockId>,
    unwind: BlockId,
}

impl Sequence {
    fn action(
        &mut self,
        build: &mut Builder,
        resume: Option<BlockId>,
        unwind: BlockId,
    ) -> LowerResult<()> {
        let state = crate::source::output_index(self.actions.len() + 2)?;
        let code = build.int(state.into());
        build.store_memory(Ty::U32, code, self.state.memory);
        self.actions.push(Action {
            state,
            resume,
            unwind,
        });
        Ok(())
    }

    fn slot(&self, lower: &Lower<'_>, build: &mut Builder, slot: u32) -> Address {
        self.base
            .offset(build, lower.layouts.tuple_offset(self.storage, slot))
    }
}

impl Lower<'_> {
    pub(super) fn poll_drop_components(
        &mut self,
        build: &mut Builder,
        (body, components, recipe): (
            Option<AsyncDropBody>,
            &AsyncDropComponents,
            Option<RecipeId>,
        ),
        (poll, output, ready): (TypeId, Slot, u32),
        (storage, returned): (TypeId, BlockId),
    ) -> LowerResult<()> {
        let receiver = u32::from(self.indirect(poll));
        let base = Address {
            memory: Memory::Pointer(Operand::parameter(receiver)),
            align: self
                .layouts
                .get(storage)
                .ok_or(Missing("native type layout"))?
                .align(),
            metadata: None,
        };
        let state = base.offset(build, self.layouts.tuple_offset(storage, 0));
        let reference = base.offset(build, self.layouts.tuple_offset(storage, 1));
        let root = self.load_pointee(reference, self.drop_owner(storage), build);
        let mut sequence = Sequence {
            base,
            root,
            state,
            poll,
            output: Address::slot(
                output,
                self.layouts
                    .get(poll)
                    .ok_or(Missing("native type layout"))?
                    .align(),
            ),
            ready,
            context: Operand::parameter(receiver + 1),
            storage,
            returned,
            finish: build.allocate_block(),
            landing: self.unwind.then(|| build.allocate_block()),
            actions: Vec::new(),
        };
        let array = match components.kind {
            ComponentsKind::Array { length, cursor } => {
                let length = match length {
                    Some(n) => build.int(n.into()),
                    None => root.metadata.ok_or(Missing("drop slice length"))?,
                };
                Some((length, sequence.slot(self, build, cursor)))
            }
            _ => None,
        };
        let dispatch = build.allocate_block();
        let code = build.load_memory(Ty::U32, state.memory);
        let start = build.allocate_block();
        let mut exceptional = None;
        if sequence.landing.is_some() {
            build.begin_drop_sequence(true);
            exceptional = build.drop_unwind.take();
        }
        build.end(End::Jump(dispatch));
        let exhausted = build.allocate_block();
        let whole_suffix = build.allocate_block();
        build.current = start;
        if let Some(body) = body {
            let child = sequence.slot(self, build, 2);
            let resume = build.allocate_block();
            sequence.action(build, Some(resume), whole_suffix)?;
            let Shape::Item(method, signature, ..) = self.source.types.get(body.constructor) else {
                unreachable!()
            };
            let method = self
                .source
                .instance_symbols
                .get(&body.constructor)
                .copied()
                .unwrap_or(method);
            let target = build.memory_address(root.memory);
            self.call_async_drop_child(
                build,
                (method, signature),
                body.child,
                child,
                &[target],
                sequence.landing,
            )?;
            build.end(End::Jump(resume));
            build.current = resume;
            let child = sequence.slot(self, build, 2);
            self.poll_drop_component(
                build,
                &sequence,
                child,
                body.resume.ok_or(Missing("drop resume block"))?,
            )?;
        } else if !matches!(components.kind, ComponentsKind::Box)
            && let Some(recipe) = recipe
            && self.source.recipes.get(recipe).method.is_some()
        {
            sequence.action(build, None, whole_suffix)?;
            let owner = build.memory_address(root.memory);
            if let Some(landing) = sequence.landing {
                build.body.insts.push(Inst::EhCleanup(landing));
            }
            let signature = self.drop_signature()?;
            self.drop_method(build, recipe, owner, signature)?;
            if sequence.landing.is_some() {
                build.end_unwind_region();
            }
        }
        let complete = build.allocate_block();
        match &components.kind {
            ComponentsKind::Product => self.emit_drop_fields(
                build,
                &mut sequence,
                &components.fields,
                (complete, exhausted),
            )?,
            ComponentsKind::Sum(variants) => {
                let owner = self.drop_owner(storage);
                for (variant, fields) in variants {
                    let active = build.allocate_block();
                    let next = build.allocate_block();
                    let selected = self.initialized_variant(build, root, owner, *variant);
                    build.end(End::Branch(selected, active, next));
                    build.current = active;
                    self.emit_drop_fields(
                        build,
                        &mut sequence,
                        &components.fields[fields.clone()],
                        (complete, exhausted),
                    )?;
                    build.current = next;
                }
                build.end(End::Jump(complete));
            }
            ComponentsKind::Array { .. } => {
                self.emit_drop_array(
                    build,
                    &mut sequence,
                    components.fields[0],
                    array.ok_or(Missing("drop array storage"))?,
                    (complete, exhausted),
                )?;
            }
            ComponentsKind::Box => {
                let shell_normal = build.allocate_block();
                let shell_unwind = build.allocate_block();
                self.emit_drop_fields(
                    build,
                    &mut sequence,
                    &components.fields,
                    (shell_normal, shell_unwind),
                )?;
                let super::super::super::destruction::Kind::OwnedBox(_, shell, _) = self
                    .source
                    .recipes
                    .get(recipe.ok_or(Missing("drop recipe"))?)
                    .kind
                else {
                    unreachable!()
                };
                build.current = shell_normal;
                sequence.action(build, None, exhausted)?;
                self.call_sync_component(build, shell, root, sequence.landing)?;
                build.end(End::Jump(complete));
                build.current = shell_unwind;
                if sequence.landing.is_some() {
                    let saved = build.drop_unwind.replace(true);
                    self.call_drop(build, shell, root)?;
                    build.drop_unwind = saved;
                }
                build.end(End::Jump(exhausted));
            }
        }
        build.current = complete;
        let done = build.int(1);
        build.store_memory(Ty::U32, done, state.memory);
        build.end(End::Jump(sequence.finish));
        build.current = dispatch;
        let mut entries = vec![(0, start), (1, sequence.finish)];
        entries.extend(
            sequence
                .actions
                .iter()
                .filter_map(|action| action.resume.map(|block| (action.state, block))),
        );
        dispatch_state(build, code, &entries, sequence.finish);
        build.current = whole_suffix;
        build.drop_unwind = exceptional;
        if exceptional.is_some()
            && let Some(recipe) = recipe
        {
            self.drop_contents(build, &self.source.recipes.get(recipe).kind, root)?;
        }
        build.end(End::Jump(exhausted));
        if let Some(landing) = sequence.landing {
            build.current = landing;
            let exception = build.exception();
            build.end_unwind_region();
            build.store(
                Ty::Ptr,
                exception,
                build.pending_unwind.ok_or(Missing("pending unwind slot"))?,
            );
            let code = build.load_memory(Ty::U32, state.memory);
            let entries: Vec<_> = sequence
                .actions
                .iter()
                .map(|action| (action.state, action.unwind))
                .collect();
            dispatch_state(build, code, &entries, exhausted);
        }
        build.current = exhausted;
        build.store_memory(Ty::U32, done, state.memory);
        if let Some((exception, _)) = build.end_drop_sequence()? {
            self.resume_unwind(build, exception)?;
            build.end(End::Unreachable);
            self.finish_drop_handlers(build, true)?;
        } else {
            build.end(End::Unreachable);
        }
        build.current = sequence.finish;
        Ok(())
    }

    fn drop_owner(&self, storage: TypeId) -> TypeId {
        let types = &self.source.types;
        let Shape::Tuple(fields) = types.get(storage) else {
            unreachable!()
        };
        let Shape::Reference(_, _, owner) = types.get(types.lists.get(fields)[1]) else {
            unreachable!()
        };
        owner
    }

    fn emit_drop_fields(
        &mut self,
        build: &mut Builder,
        sequence: &mut Sequence,
        fields: &[Component],
        (normal, unwind): (BlockId, BlockId),
    ) -> LowerResult<()> {
        let owner = self.drop_owner(sequence.storage);
        let mut suffixes: Vec<_> = fields.iter().map(|_| build.allocate_block()).collect();
        suffixes.push(unwind);
        for (index, field) in fields.iter().enumerate() {
            let address = self.component_address(build, sequence.root, owner, field.place)?;
            self.emit_drop_component(build, sequence, *field, address, suffixes[index + 1])?;
        }
        build.end(End::Jump(normal));
        for (index, field) in fields.iter().enumerate() {
            build.current = suffixes[index];
            if sequence.landing.is_some()
                && let Some(sync) = field.sync
            {
                let address = self.component_address(build, sequence.root, owner, field.place)?;
                let saved = build.drop_unwind.replace(true);
                self.call_drop(build, sync, address)?;
                build.drop_unwind = saved;
            }
            build.end(End::Jump(suffixes[index + 1]));
        }
        Ok(())
    }

    fn component_address(
        &self,
        build: &mut Builder,
        root: Address,
        owner: TypeId,
        place: ComponentPlace,
    ) -> LowerResult<Address> {
        Ok(match place {
            ComponentPlace::Tuple(index) => {
                root.offset(build, self.layouts.tuple_offset(owner, index))
            }
            ComponentPlace::Field(field) => {
                root.offset(build, self.layouts.field_offset(owner, field))
            }
            ComponentPlace::Box(field) => {
                let (_, target) = self
                    .source
                    .aggregates
                    .box_storage(&self.source.types, owner)
                    .ok_or(Missing("box storage field"))?;
                self.box_payload(root, owner, field, target, build)
            }
            ComponentPlace::Element => unreachable!(),
        })
    }

    fn emit_drop_component(
        &mut self,
        build: &mut Builder,
        sequence: &mut Sequence,
        field: Component,
        owner: Address,
        suffix: BlockId,
    ) -> LowerResult<()> {
        if let Some(child) = field.child {
            let child_storage = self
                .source
                .types
                .frame_storage(child)
                .ok_or(Missing("resumable frame storage"))?;
            let Shape::Tuple(fields) = self.source.types.get(child_storage) else {
                unreachable!()
            };
            let child = sequence.slot(self, build, field.slot);
            let resume = build.allocate_block();
            sequence.action(build, Some(resume), suffix)?;
            let state = child.offset(build, self.layouts.tuple_offset(child_storage, 0));
            let zero = build.int(0);
            build.store_memory(
                self.ty(self.source.types.lists.get(fields)[0]).0,
                zero,
                state.memory,
            );
            let reference = child.offset(build, self.layouts.tuple_offset(child_storage, 1));
            let pointer = build.memory_address(owner.memory);
            build.store_memory(Ty::Ptr, pointer, reference.memory);
            if let Some(metadata) = owner.metadata {
                let address = reference.offset(build, 8);
                let ty = if self.object_storage_tail(field.target).is_some() {
                    Ty::Ptr
                } else {
                    Ty::I64
                };
                build.store_memory(ty, metadata, address.memory);
            }
            build.end(End::Jump(resume));
            build.current = resume;
            let child = sequence.slot(self, build, field.slot);
            self.poll_drop_component(
                build,
                sequence,
                child,
                field.resume.ok_or(Missing("component resume block"))?,
            )?;
        } else if let Some(sync) = field.sync {
            sequence.action(build, None, suffix)?;
            self.call_sync_component(build, sync, owner, sequence.landing)?;
        }
        Ok(())
    }

    fn emit_drop_array(
        &mut self,
        build: &mut Builder,
        sequence: &mut Sequence,
        field: Component,
        (length, cursor): (Operand, Address),
        (normal, unwind): (BlockId, BlockId),
    ) -> LowerResult<()> {
        let zero = build.int(0);
        let one = build.int(1);
        let header = build.allocate_block();
        let each = build.allocate_block();
        let suffix = build.allocate_block();
        let stride = self
            .layouts
            .get(field.target)
            .ok_or(Missing("native type layout"))?
            .size;
        build.store_memory(Ty::I64, zero, cursor.memory);
        build.end(End::Jump(header));
        build.current = header;
        let index = build.load_memory(Ty::I64, cursor.memory);
        let more = build.cmp(Cmp::ULt, Ty::I64, index, length);
        build.end(End::Branch(more, each, normal));
        build.current = each;
        let element_size = build.int(stride.into());
        let offset = build.binary(model::Binary::Mul, Ty::I64, index, element_size);
        let address = sequence.root.indexed(build, offset, stride);
        self.emit_drop_component(build, sequence, field, address, suffix)?;
        let index = build.load_memory(Ty::I64, cursor.memory);
        let next = build.binary(model::Binary::Add, Ty::I64, index, one);
        build.store_memory(Ty::I64, next, cursor.memory);
        build.end(End::Jump(header));
        build.current = suffix;
        if sequence.landing.is_some()
            && let Some(sync) = field.sync
        {
            let index = build.load_memory(Ty::I64, cursor.memory);
            let next = build.binary(model::Binary::Add, Ty::I64, index, one);
            let saved = build.drop_unwind.replace(true);
            self.drop_interval_from(build, sequence.root, sync, next, length)?;
            build.drop_unwind = saved;
        }
        build.end(End::Jump(unwind));
        Ok(())
    }

    fn poll_drop_component(
        &mut self,
        build: &mut Builder,
        sequence: &Sequence,
        child: Address,
        resume: (DefId, TypeId),
    ) -> LowerResult<()> {
        let pointer = build.memory_address(child.memory);
        self.call_async_drop_child(
            build,
            resume,
            sequence.poll,
            sequence.output,
            &[pointer, sequence.context],
            sequence.landing,
        )?;
        let next = build.allocate_block();
        let ready = self.initialized_variant(build, sequence.output, sequence.poll, sequence.ready);
        build.end(End::Branch(ready, next, sequence.returned));
        build.current = next;
        Ok(())
    }

    fn call_sync_component(
        &mut self,
        build: &mut Builder,
        recipe: RecipeId,
        address: Address,
        landing: Option<BlockId>,
    ) -> LowerResult<()> {
        if let Some(landing) = landing {
            build.body.insts.push(Inst::EhCleanup(landing));
        }
        self.call_drop(build, recipe, address)?;
        if landing.is_some() {
            build.end_unwind_region();
        }
        Ok(())
    }
}

fn dispatch_state(
    build: &mut Builder,
    state: Operand,
    entries: &[(u32, BlockId)],
    fallback: BlockId,
) {
    match entries {
        [] => build.end(End::Jump(fallback)),
        &[(code, target)] => {
            let code = build.int(code.into());
            let found = build.cmp(Cmp::Eq, Ty::U32, state, code);
            build.end(End::Branch(found, target, fallback));
        }
        _ => {
            let half = entries.len() / 2;
            let pivot = build.int(entries[half].0.into());
            let left = build.allocate_block();
            let right = build.allocate_block();
            let smaller = build.cmp(Cmp::ULt, Ty::U32, state, pivot);
            build.end(End::Branch(smaller, left, right));
            build.current = left;
            dispatch_state(build, state, &entries[..half], fallback);
            build.current = right;
            dispatch_state(build, state, &entries[half..], fallback);
        }
    }
}
