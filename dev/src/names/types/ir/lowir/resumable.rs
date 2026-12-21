use super::super::Block;
use super::super::build::resumable::{FrameKind, GeneratorFrame, Storage};
use super::caller::CallerOperand;
use super::model::Cmp;
use super::{
    Address, BlockId, Body, Builder, Convert, DefId, End, HashMap, Lower, Memory, Operand, Shape,
    Slot, Terminator, Ty, TypeId, ValueId,
};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;
use crate::source::output_index;

const FUTURE_RUNNING: u32 = 1;
const FUTURE_COMPLETE: u32 = 2;
const LINEAR_DISPATCH_LIMIT: usize = 32;

pub(super) struct GeneratorDispatch {
    pub(super) order: Vec<BlockId>,
    numbers: Vec<BlockId>,
    entries: Vec<BlockId>,
    yield_tags: Vec<u32>,
    resumed: Vec<bool>,
    tag: Ty,
    receiver: Slot,
    state: Memory,
    dispatch: BlockId,
    complete: BlockId,
    invalid: BlockId,
    panics: [Option<(DefId, TypeId)>; 2],
    caller: Option<CallerOperand>,
    wide: bool,
    direct_panic_edges: bool,
}

impl GeneratorDispatch {
    pub(super) fn new(
        lower: &Lower<'_>,
        build: &mut Builder,
        body: &Body,
        order: &[BlockId],
        frame: &GeneratorFrame,
    ) -> LowerResult<Self> {
        let blocks = lower.source.model.blocks(body);
        let Shape::Tuple(fields) = lower.source.types.get(frame.storage) else {
            unreachable!()
        };
        let tag = lower.ty(lower.source.types.lists.get(fields)[0]).0;
        let panics = [
            frame.kind.completed_panic(),
            frame.kind.poisoned_panic(lower.unwind),
        ]
        .map(|role| lower.panic_target(role?));
        let separate_invalid = frame.kind.pinned() || panics[1].is_some();
        let mut authored = order.to_vec();
        // Reserve the loop exit beside its header. Other labels follow the
        // authored order, with each yield immediately preceding its resume.
        let exit_headers: HashMap<_, _> = frame.loop_exits.iter().copied().collect();
        authored.sort_unstable_by_key(|id| {
            let owner = exit_headers.get(id).unwrap_or(id);
            let block = &blocks[owner.index()];
            (block.statements.start, block.statements.end, *owner, *id)
        });
        let mut entries = vec![BlockId::new(0)];
        let mut yield_tags = vec![0; blocks.len()];
        let mut resumed = vec![false; blocks.len()];
        resumed[0] = true;
        let suspensions = if frame.kind == FrameKind::Future {
            &frame.await_blocks
        } else {
            authored.as_slice()
        };
        for &id in suspensions {
            if let Terminator::Yield(_, continuation) = blocks[id.index()].terminator {
                yield_tags[id.index()] = output_index(entries.len() + 2)?;
                resumed[continuation.index()] = true;
                entries.push(continuation);
            }
        }
        let wide = entries.len() > LINEAR_DISPATCH_LIMIT;
        let direct_panic_edges = !wide && panics.iter().all(Option::is_some);
        let dispatch_size = if wide {
            3
        } else {
            entries.len() + if direct_panic_edges { 1 } else { 2 }
        };
        let dispatch: Vec<_> = (0..dispatch_size).map(|_| build.allocate_block()).collect();
        let complete = build.allocate_block();
        let invalid = if separate_invalid {
            build.allocate_block()
        } else {
            build.panic_block()
        };
        let mut numbers = vec![BlockId::new(0); invalid.index() + 1];
        let (dispatch_checks, cold_check) =
            dispatch.split_at(dispatch.len() - usize::from(direct_panic_edges));
        for (index, id) in dispatch_checks
            .iter()
            .copied()
            .chain((!direct_panic_edges).then_some(complete))
            .chain(authored)
            .chain(cold_check.iter().copied())
            .chain(direct_panic_edges.then_some(complete))
            .chain([invalid])
            .enumerate()
        {
            numbers[id.index()] = BlockId::new(index);
        }
        let order = Self::order(blocks, &entries);
        let receiver = build.slot(Ty::Ptr);
        Ok(Self {
            order,
            numbers,
            entries,
            yield_tags,
            resumed,
            tag,
            receiver,
            state: Memory::Slot(receiver),
            dispatch: dispatch[0],
            complete,
            invalid,
            panics,
            caller: None,
            wide,
            direct_panic_edges,
        })
    }

    fn order(blocks: &[Block], entries: &[BlockId]) -> Vec<BlockId> {
        // Each continuation is an independent entry. A yield leaves the
        // function, so there is no native edge to its next block.
        let mut pending = Vec::new();
        let mut visited = vec![false; blocks.len()];
        let mut order = Vec::new();
        for &entry in entries {
            pending.push((entry, false));
            while let Some((id, returning)) = pending.pop() {
                if returning {
                    order.push(id);
                } else if !std::mem::replace(&mut visited[id.index()], true) {
                    pending.push((id, true));
                    let successors = match blocks[id.index()].terminator {
                        Terminator::Yield(..) => [None, None],
                        Terminator::FalseEdge(real, _) => [Some(real), None],
                        terminator => terminator.successors(),
                    };
                    pending.extend(
                        successors
                            .into_iter()
                            .rev()
                            .flatten()
                            .map(|next| (next, false)),
                    );
                }
            }
        }
        order.reverse();
        order
    }

    pub(super) fn start(
        &mut self,
        lower: &mut Lower<'_>,
        build: &mut Builder,
        body: &Body,
        frame: &GeneratorFrame,
    ) -> LowerResult<()> {
        if self
            .panics
            .iter()
            .flatten()
            .any(|&(target, _)| lower.source.tracks_caller(target))
        {
            // Both invalid states report the generated body's origin. Reuse
            // that location and materialize the address on the failing edge.
            self.caller = Some(lower.locate_frame_caller(body)?);
        }
        let first = self.dispatch.index();
        build.current = self.dispatch;
        let result = lower
            .generator_result
            .ok_or(Missing("generator result type"))?;
        let receiver = Operand::parameter(u32::from(lower.indirect(result)));
        build.store(Ty::Ptr, receiver, self.receiver);
        let pointer = build.load(Ty::Ptr, self.receiver);
        let base = Address {
            memory: Memory::Pointer(pointer),
            align: lower
                .layouts
                .get(frame.storage)
                .ok_or(Missing("native type layout"))?
                .align(),
            metadata: None,
        };
        if let Some(cleanup) = &frame.cleanup {
            lower.bind_frame_drop_flags(build, base, frame.storage, cleanup.flag_count())?;
        }
        if self.wide {
            lower.frame_base = Some((frame.storage, base));
        } else {
            let mut locals = vec![None; lower.slots.len()].into_boxed_slice();
            for (index, storage) in frame.saved.iter().enumerate() {
                let offset = lower
                    .layouts
                    .tuple_offset(frame.storage, output_index(index + 1)?);
                let address = base.offset(build, offset);
                match *storage {
                    Storage::Local(local) => locals[local.index()] = Some(address),
                    Storage::Value(value) => {
                        lower.frame_values.insert(value, address);
                    }
                }
            }
            lower.frame_locals = Some(locals);
        }
        let tag_offset = lower.layouts.tuple_offset(frame.storage, 0);
        self.state = base.offset(build, tag_offset).memory;
        let state = build.load_memory(self.tag, self.state);
        if self.direct_panic_edges {
            // Ordinary polling takes the fresh or pending edge. Only an
            // invalid resume needs to distinguish completion from poisoning.
            for (index, &entry) in self.entries.iter().enumerate() {
                let code = if index == 0 {
                    0
                } else {
                    output_index(index + 2)?
                };
                let next = BlockId::new(first + index + 1);
                self.branch_state(build, state, Cmp::Eq, code, [entry, next]);
                build.current = next;
            }
            self.branch_state(
                build,
                state,
                Cmp::Eq,
                FUTURE_COMPLETE,
                [self.complete, self.invalid],
            );
            return Ok(());
        }
        for (index, target) in std::iter::once(self.complete)
            .chain(self.entries.iter().copied())
            .enumerate()
        {
            if self.wide && index == 2 {
                self.dispatch_pending(build, state, 3, &self.entries[1..])?;
                return Ok(());
            }
            let code = match index {
                0 => {
                    if frame.kind.pinned() {
                        FUTURE_COMPLETE as usize
                    } else {
                        1
                    }
                }
                1 => 0,
                n => n + 1,
            };
            let next = BlockId::new(first + index + 1);
            self.branch_state(build, state, Cmp::Eq, output_index(code)?, [target, next]);
            build.current = next;
        }
        build.end(End::Jump(self.invalid));
        Ok(())
    }

    fn branch_state(
        &self,
        build: &mut Builder,
        state: Operand,
        comparison: Cmp,
        code: u32,
        [yes, no]: [BlockId; 2],
    ) {
        let code = build.int(u128::from(code));
        let test = build.cmp(comparison, self.tag, state, code);
        let test = build.convert(Convert::Trunc, Ty::I1, Ty::I64, test);
        build.end(End::Branch(test, yes, no));
    }

    fn dispatch_pending(
        &self,
        build: &mut Builder,
        state: Operand,
        first: u32,
        pending: &[BlockId],
    ) -> LowerResult<()> {
        if let &[target] = pending {
            self.branch_state(build, state, Cmp::Eq, first, [target, self.invalid]);
            return Ok(());
        }
        let middle = pending.len() / 2;
        let split = output_index(first as usize + middle)?;
        let left = build.allocate_block();
        let right = build.allocate_block();
        self.branch_state(build, state, Cmp::ULt, split, [left, right]);
        build.current = left;
        self.dispatch_pending(build, state, first, &pending[..middle])?;
        build.current = right;
        self.dispatch_pending(build, state, split, &pending[middle..])?;
        Ok(())
    }

    pub(super) fn enter(
        &self,
        lower: &mut Lower<'_>,
        build: &mut Builder,
        body: &Body,
        frame: &GeneratorFrame,
    ) -> LowerResult<()> {
        let id = build.current;
        if self.resumed[id.index()] {
            self.set_tag(
                build,
                if frame.kind.pinned() {
                    FUTURE_RUNNING
                } else {
                    2
                },
            );
        }
        let start = frame.reloads.partition_point(|&(block, _)| block < id);
        for &(block, value) in &frame.reloads[start..] {
            if block != id {
                break;
            }
            let ty = lower.source.model.value(body, value).ty;
            let address = lower
                .frame_value(value, build)
                .ok_or(Missing("saved frame value"))?;
            if let Some(layout) = lower.object_layout(ty) {
                let slot = build.object(layout.size, layout.align());
                build.copy_object(
                    layout.size,
                    layout.align(),
                    address.memory,
                    Memory::Slot(slot),
                );
                lower.objects.insert(value, slot);
            } else {
                lower.values[value.index()] =
                    Some(build.load_memory(lower.ty(ty).0, address.memory));
            }
        }
        Ok(())
    }

    pub(super) fn save(lower: &Lower<'_>, build: &mut Builder, body: &Body, value: ValueId) {
        if let Some(address) = lower.frame_value(value, build) {
            let ty = lower.source.model.value(body, value).ty;
            lower.store_value(build, ty, value, address);
        }
    }

    fn set_tag(&self, build: &mut Builder, state: u32) {
        let value = build.int(u128::from(state));
        build.store_memory(self.tag, value, self.state);
    }

    pub(super) fn yield_item(
        &self,
        lower: &Lower<'_>,
        build: &mut Builder,
        (block, item): (BlockId, ValueId),
        frame: &GeneratorFrame,
    ) -> LowerResult<End> {
        let tag = self.yield_tags[block.index()];
        if tag == 0 {
            return Err(Missing("resume state for suspension"));
        }
        self.set_tag(build, tag);
        Ok(if frame.kind == FrameKind::Future {
            lower.generator_return(build, frame.variants[1], None)?
        } else {
            lower.generator_return(build, frame.variants[0], Some(item))?
        })
    }

    pub(super) fn finish(
        &self,
        lower: &mut Lower<'_>,
        build: &mut Builder,
        frame: &GeneratorFrame,
    ) -> LowerResult<()> {
        build.current = self.complete;
        if frame.kind.completed_panic().is_some() {
            self.panic_on_resume(lower, build, self.panics[0])?;
        } else {
            let end = lower.generator_return(build, frame.variants[1], None)?;
            build.end(end);
        }
        build.current = self.invalid;
        if build.panic != Some(self.invalid) && frame.kind.poisoned_panic(lower.unwind).is_some() {
            self.panic_on_resume(lower, build, self.panics[1])?;
        }
        lower.finish_panic_block(build)?;
        build.number_source_blocks(&self.numbers);
        Ok(())
    }

    fn panic_on_resume(
        &self,
        lower: &mut Lower<'_>,
        build: &mut Builder,
        target: Option<(DefId, TypeId)>,
    ) -> LowerResult<()> {
        let end = if let Some(target) = target {
            let caller = if lower.source.tracks_caller(target.0) {
                Some(
                    self.caller
                        .ok_or(Missing("generator panic caller"))?
                        .emit(build),
                )
            } else {
                None
            };
            lower.panic_call(target, caller)?.emit(build, []);
            End::Unreachable
        } else {
            End::Jump(build.panic_block())
        };
        build.end(end);
        Ok(())
    }

    pub(super) fn complete(
        &self,
        lower: &Lower<'_>,
        build: &mut Builder,
        frame: &GeneratorFrame,
        value: ValueId,
    ) -> LowerResult<End> {
        Ok(match frame.kind {
            FrameKind::Future => {
                self.set_tag(build, FUTURE_COMPLETE);
                lower.generator_return(build, frame.variants[0], Some(value))?
            }
            FrameKind::Coroutine => {
                self.set_tag(build, FUTURE_COMPLETE);
                lower.generator_return(build, frame.variants[1], Some(value))?
            }
            FrameKind::Generator => {
                self.set_tag(build, 1);
                lower.generator_return(build, frame.variants[1], None)?
            }
        })
    }
}

impl Lower<'_> {
    fn frame_address(&self, field: Storage, build: &mut Builder) -> Option<Address> {
        let (storage, base) = self.frame_base?;
        let index = self.frame_saved?.slot(field)?;
        let offset = self
            .layouts
            .tuple_offset(storage, u32::try_from(index + 1).ok()?);
        Some(base.offset(build, offset))
    }

    pub(super) fn frame_local(
        &self,
        local: super::super::LocalId,
        build: &mut Builder,
    ) -> Option<Address> {
        if let Some(locals) = &self.frame_locals {
            locals[local.index()]
        } else {
            self.frame_address(Storage::Local(local), build)
        }
    }

    fn frame_value(&self, value: ValueId, build: &mut Builder) -> Option<Address> {
        if self.frame_locals.is_some() {
            self.frame_values.get(&value).copied()
        } else {
            self.frame_address(Storage::Value(value), build)
        }
    }

    pub(super) fn pinned_value(&self, value: ValueId, build: &mut Builder) -> Option<Address> {
        (self.frame_saved?.kind == FrameKind::Future)
            .then(|| self.frame_value(value, build))
            .flatten()
    }

    pub(super) fn drop_future(
        &mut self,
        build: &mut Builder,
        address: Address,
        frame: TypeId,
        states: std::ops::Range<u32>,
    ) -> LowerResult<()> {
        let storage = self
            .source
            .types
            .frame_storage(frame)
            .ok_or(Missing("resumable frame storage"))?;
        let Shape::Tuple(fields) = self.source.types.get(storage) else {
            unreachable!()
        };
        let tag = self.ty(self.source.types.lists.get(fields)[0]).0;
        let state = address.offset(build, self.layouts.tuple_offset(storage, 0));
        let current = build.load_memory(tag, state.memory);
        let complete = build.int(u128::from(FUTURE_COMPLETE));
        build.store_memory(tag, complete, state.memory);
        let parts = self.source.recipes.frame_parts(frame);
        if let Some(parts) = parts {
            self.bind_frame_drop_flags(build, address, storage, parts.flags)?;
        }
        let finish = build.allocate_block();
        for (code, steps) in self.source.recipes.variants(states) {
            let active = build.allocate_block();
            let next = build.allocate_block();
            let selected = build.int(u128::from(*code));
            let test = build.cmp(Cmp::Eq, tag, current, selected);
            build.end(End::Branch(test, active, next));
            build.current = active;
            if let Some(parts) = parts {
                for (offset, range) in &parts.fields[steps.start as usize..steps.end as usize] {
                    let owner = address.offset(build, *offset);
                    self.drop_parts(build, owner, &parts.steps, range.start, range.end, false)?;
                }
            } else {
                self.drop_fields(build, address, steps.clone())?;
            }
            build.end(End::Jump(finish));
            build.current = next;
        }
        build.end(End::Jump(finish));
        build.current = finish;
        self.frame_drop_flags = None;
        Ok(())
    }

    fn bind_frame_drop_flags(
        &mut self,
        build: &mut Builder,
        base: Address,
        storage: TypeId,
        flags: u32,
    ) -> LowerResult<()> {
        if flags == 0 {
            return Ok(());
        }
        let Shape::Tuple(fields) = self.source.types.get(storage) else {
            unreachable!()
        };
        let field = output_index(self.source.types.lists.get(fields).len())? - 1;
        let offset = self.layouts.tuple_offset(storage, field);
        self.frame_drop_flags = Some((base.offset(build, offset), flags));
        Ok(())
    }

    pub(super) fn saved_array_index(
        &self,
        kind: super::super::ProjectionKind,
    ) -> Option<(ValueId, u64)> {
        let frame = self.frame_saved?;
        let super::super::ProjectionKind::Index { array, index } = kind else {
            return None;
        };
        let Shape::Array(element, _) = self.source.types.get(array) else {
            return None;
        };
        frame.slot(Storage::Value(index))?;
        Some((index, self.layouts.get(element)?.size))
    }

    fn generator_return(
        &self,
        build: &mut Builder,
        variant: u32,
        item: Option<ValueId>,
    ) -> LowerResult<End> {
        let result = self
            .generator_result
            .ok_or(Missing("generator result type"))?;
        let layout = self
            .object_layout(result)
            .ok_or(Missing("aggregate layout"))?;
        let slot = build.object(layout.size, layout.align());
        self.store_tag(build, slot, result, layout, variant);
        if let Some(item) = item {
            let field = self.source.aggregates.variants[variant as usize]
                .fields
                .start;
            let ty = self.source.aggregates.field_type(result, field);
            let target = Address::slot(slot, layout.align())
                .offset(build, self.layouts.field_offset(result, field));
            self.store_value(build, ty, item, target);
        }
        Ok(if let Some(tag) = self.abi_tag(result) {
            End::Return(Some(self.abi_load_slot(build, result, tag, slot)))
        } else {
            build.copy_object(
                layout.size,
                layout.align(),
                Memory::Slot(slot),
                Memory::Pointer(Operand::parameter(0)),
            );
            End::Return(None)
        })
    }
}
