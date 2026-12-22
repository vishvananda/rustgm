use super::calls::IntrinsicCall;
use super::model::{Binary, Cmp, Convert, OperandKind};
use super::{
    Builder, Callee, End, Layout, Lower, Memory, Operand, Procedure, Shape, SignatureId, Symbol,
    Ty, TypeId, UNIT, ValueId,
};
use super::{Missing, Result};
use crate::names::external::MemoryOp;
use crate::names::source_bindings::SourceIntrinsic;
use crate::names::types::ir::lowir::LowerResult;

const INTEGER_CHUNKS: [(u64, Ty); 4] = [(8, Ty::I64), (4, Ty::I32), (2, Ty::I16), (1, Ty::I8)];

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum Runtime {
    Compare,
    Copy,
    Move,
    Set,
}

impl Runtime {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Compare => "memcmp",
            Self::Copy => "memcpy",
            Self::Move => "memmove",
            Self::Set => "memset",
        }
    }
}

impl Lower<'_> {
    fn memory_signature(&mut self, op: Runtime) -> LowerResult<SignatureId> {
        if let Some(id) = self.memory_runtime[op as usize] {
            return Ok(id);
        }
        let second = if op == Runtime::Set { Ty::I32 } else { Ty::Ptr };
        let result = if op == Runtime::Compare {
            Ty::I32
        } else {
            Ty::Ptr
        };
        let id = self
            .program
            .signature([Ty::Ptr, second, Ty::I64], result, false)?;
        self.memory_runtime[op as usize] = Some(id);
        self.demand(Symbol::Memory(op));
        Ok(id)
    }

    fn transfer_layout(&self, signature: TypeId) -> (TypeId, Layout) {
        let Shape::Function { parameters, .. } = self.source.types.get(signature) else {
            unreachable!()
        };
        let pointer = self.source.types.lists.get(parameters)[0];
        let Shape::Pointer(_, element) = self.source.types.get(pointer) else {
            unreachable!()
        };
        let layout = self
            .layouts
            .object_concrete(&self.source.types, element)
            .unwrap_or_else(|| match self.source.types.get(element) {
                Shape::Primitive(primitive) => {
                    Layout::scalar(crate::names::types::layout::primitive_size(primitive))
                }
                Shape::Tuple(_) if element == UNIT => Layout::scalar(0),
                _ => unreachable!(),
            });
        (element, layout)
    }

    // Only direct calls have the caller's count. A disjoint constant
    // transfer is one byte-preserving object copy. Overlap still requires
    // memmove and volatile operations keep their own lowering.
    pub(super) fn inline_bulk(
        &mut self,
        build: &mut Builder,
        operation: MemoryOp,
        signature: TypeId,
        inputs: &[ValueId],
    ) -> Result<bool> {
        if !matches!(
            operation,
            MemoryOp::CopyNonoverlapping | MemoryOp::Copy | MemoryOp::WriteBytes
        ) {
            return Ok(false);
        }
        let (_, layout) = self.transfer_layout(signature);
        let count = self.operand(inputs[2])?;
        if layout.size == 0 || matches!(count.kind(), OperandKind::Small(0)) {
            return Ok(true);
        }
        let first = self.operand(inputs[0])?;
        let second = self.operand(inputs[1])?;
        if operation == MemoryOp::CopyNonoverlapping
            && let OperandKind::Small(n) = count.kind()
            && let Some(bytes) = layout.size.checked_mul(u64::from(n))
            && u32::try_from(bytes).is_ok()
        {
            build.copy_object(
                bytes,
                layout.align(),
                Memory::Pointer(first),
                Memory::Pointer(second),
            );
            return Ok(true);
        }
        if !self.statics.libc {
            return Ok(false);
        }
        self.memory_call(build, operation, layout, [first, second, count])?;
        Ok(true)
    }

    fn memory_call(
        &mut self,
        build: &mut Builder,
        operation: MemoryOp,
        layout: Layout,
        [first, second, count]: [Operand; 3],
    ) -> LowerResult<()> {
        let (runtime, dest, src) = match operation {
            MemoryOp::CopyNonoverlapping => (Runtime::Copy, second, first),
            MemoryOp::Copy => (Runtime::Move, second, first),
            MemoryOp::WriteBytes => {
                let byte = build.convert(Convert::ZExt, Ty::I32, Ty::U8, second);
                (Runtime::Set, first, byte)
            }
            _ => unreachable!(),
        };
        let bytes = if layout.size == 1 {
            count
        } else {
            let size = build.int(layout.size.into());
            build.binary(Binary::Mul, Ty::I64, count, size)
        };
        build.call(
            Callee::Direct(Symbol::Memory(runtime)),
            self.memory_signature(runtime)?,
            Ty::Ptr,
            [dest, src, bytes],
        );
        Ok(())
    }

    fn bulk_memory(
        &mut self,
        build: &mut Builder,
        layout: Layout,
        operation: MemoryOp,
    ) -> LowerResult<()> {
        let count = Operand::parameter(2);
        let zero = build.int(0);
        let empty = build.cmp(Cmp::Eq, Ty::I64, count, zero);
        let done = build.allocate_block();
        let work = build.allocate_block();
        build.end(End::Branch(empty, done, work));
        build.current = work;

        self.memory_call(
            build,
            operation,
            layout,
            [Operand::parameter(0), Operand::parameter(1), count],
        )?;
        build.end(End::Jump(done));
        build.current = done;
        build.end(End::Return(None));
        Ok(())
    }

    pub(super) fn inline_memory_comparison(
        &mut self,
        operation: SourceIntrinsic,
        parameters: &[TypeId],
        inputs: &[ValueId],
        build: &mut Builder,
    ) -> Result<Operand> {
        let left = self.operand(inputs[0])?;
        let right = self.operand(inputs[1])?;
        let equality = operation == SourceIntrinsic::RawEq;
        let len = if equality {
            let Shape::Reference(false, _, ty) = self.source.types.get(parameters[0]) else {
                return Err(Missing("raw equality referent").into());
            };
            let size = self
                .layouts
                .get(ty)
                .ok_or(Missing("intrinsic operand layout"))?
                .size;
            if size <= 16 {
                return Ok(short_raw_eq(build, (left, right), size));
            }
            build.int(size.into())
        } else {
            self.operand(inputs[2])?
        };
        let signature = self.memory_signature(Runtime::Compare)?;
        let ordering = build
            .call(
                Callee::Direct(Symbol::Memory(Runtime::Compare)),
                signature,
                Ty::I32,
                [left, right, len],
            )
            .ok_or(Missing("memory comparison result"))?;
        Ok(if equality {
            let zero = build.int(0);
            let equal = build.cmp(Cmp::Eq, Ty::I32, ordering, zero);
            build.convert(Convert::Trunc, Ty::I1, Ty::I64, equal)
        } else {
            ordering
        })
    }

    pub(super) fn volatile_procedure(
        &mut self,
        symbol: Symbol,
        function: TypeId,
        op: SourceIntrinsic,
        element: TypeId,
    ) -> LowerResult<Procedure> {
        use SourceIntrinsic::{
            UnalignedVolatileLoad, UnalignedVolatileStore, VolatileCopy,
            VolatileCopyNonoverlapping, VolatileFill, VolatileLoad, VolatileStore,
        };
        let size = self
            .layouts
            .get(element)
            .ok_or(Missing("native type layout"))?
            .size;
        let signature = self.signature(function)?;
        let mut build = Builder::new(1);
        let first = Operand::parameter(0);
        let second = Operand::parameter(1);
        if size == 0 {
            build.end(End::Return(None));
        } else {
            match op {
                VolatileCopy | VolatileCopyNonoverlapping => {
                    let stride = build.int(size.into());
                    let bytes = build.binary(Binary::Mul, Ty::I64, Operand::parameter(2), stride);
                    copy_storage(
                        &mut build,
                        (second, first),
                        bytes,
                        (true, true),
                        op == VolatileCopy,
                    );
                }
                VolatileFill => fill(&mut build, size, true),
                VolatileLoad | UnalignedVolatileLoad | VolatileStore | UnalignedVolatileStore => {
                    let read = matches!(op, VolatileLoad | UnalignedVolatileLoad);
                    if self.indirect(element) {
                        let bytes = build.int(size.into());
                        copy_storage(&mut build, (second, first), bytes, (read, !read), false);
                    } else {
                        let ty = self.abi_type(element);
                        let result = if self.exact_abi_size(element) {
                            if read {
                                Some(build.load_volatile(ty, first))
                            } else {
                                build.store_volatile(ty, second, first);
                                None
                            }
                        } else {
                            let layout = self
                                .object_layout(element)
                                .ok_or(Missing("compact object layout"))?;
                            let slot = build.object(layout.size, layout.align());
                            let addr = build.memory_address(Memory::Slot(slot));
                            if read {
                                copy_small_volatile(
                                    &mut build,
                                    first,
                                    addr,
                                    layout.size,
                                    (true, false),
                                );
                                Some(self.abi_load_slot(&mut build, element, ty, slot))
                            } else {
                                self.abi_store_slot(&mut build, element, ty, second, slot);
                                copy_small_volatile(
                                    &mut build,
                                    addr,
                                    first,
                                    layout.size,
                                    (false, true),
                                );
                                None
                            }
                        };
                        build.end(End::Return(result));
                    }
                }
                _ => unreachable!(),
            }
        }
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }

    pub(super) fn transmute_procedure(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
    ) -> LowerResult<Procedure> {
        let Shape::Function {
            parameters, result, ..
        } = self.source.types.get(signature)
        else {
            unreachable!();
        };
        let input = self.source.types.lists.get(parameters)[0];
        let input_ty = self.abi_type(input);
        let result_ty = self.abi_type(result);
        let source_indirect = self.indirect(input);
        let result_indirect = self.indirect(result);
        let source = Operand::parameter(u32::from(result_indirect));
        let target = Memory::Pointer(Operand::parameter(0));
        let mut build = Builder::new(1);
        let output = if result_indirect {
            if source_indirect {
                let a = self
                    .object_layout(input)
                    .ok_or(Missing("aggregate layout"))?;
                let b = self
                    .object_layout(result)
                    .ok_or(Missing("aggregate layout"))?;
                build.copy_object(
                    a.size,
                    a.align().min(b.align()),
                    Memory::Pointer(source),
                    target,
                );
            } else {
                let b = self
                    .object_layout(result)
                    .ok_or(Missing("compact object layout"))?;
                self.abi_store_memory(&mut build, input, input_ty, source, target, b.align());
            }
            None
        } else if result_ty == Ty::Void {
            None
        } else if source_indirect {
            let a = self
                .object_layout(input)
                .ok_or(Missing("compact object layout"))?;
            Some(self.abi_load_memory(
                &mut build,
                result,
                result_ty,
                Memory::Pointer(source),
                a.align(),
            ))
        } else if input_ty == result_ty {
            Some(source)
        } else {
            let size = u64::from(input_ty.width().div_ceil(8));
            let slot = Memory::Slot(build.object(
                size,
                u32::try_from(size).map_err(|_| Missing("representable native size"))?,
            ));
            build.store_memory(input_ty, source, slot);
            Some(build.load_memory(result_ty, slot))
        };
        build.end(End::Return(output));
        Ok(Procedure {
            symbol,
            signature: self.signature(signature)?,
            body: Some(build.body),
        })
    }

    pub(super) fn inline_volatile(
        &self,
        operation: MemoryOp,
        signature: TypeId,
        inputs: &[ValueId],
        build: &mut Builder,
    ) -> IntrinsicCall {
        let Shape::Function { parameters, .. } = self.source.types.get(signature) else {
            unreachable!()
        };
        let pointer_ty = self.source.types.lists.get(parameters)[0];
        let Shape::Pointer(_, element) = self.source.types.get(pointer_ty) else {
            unreachable!()
        };
        if self.object_layout(element).is_some() {
            return IntrinsicCall::Ordinary;
        }
        let ty = self.abi_type(element);
        if ty == Ty::Void {
            return IntrinsicCall::Lowered(None);
        }
        let Some(pointer) = self.values[inputs[0].index()] else {
            return IntrinsicCall::Ordinary;
        };
        match operation {
            MemoryOp::ReadVolatile => {
                IntrinsicCall::Lowered(Some(build.load_volatile(ty, pointer)))
            }
            MemoryOp::WriteVolatile => {
                let Some(value) = self.values[inputs[1].index()] else {
                    return IntrinsicCall::Ordinary;
                };
                build.store_volatile(ty, value, pointer);
                IntrinsicCall::Lowered(None)
            }
            _ => IntrinsicCall::Ordinary,
        }
    }

    fn transfer(&self, build: &mut Builder, op: MemoryOp, element: TypeId, layout: Layout) {
        let p0 = Operand::parameter(0);
        let p1 = Operand::parameter(1);
        let read = matches!(
            op,
            MemoryOp::Read | MemoryOp::ReadUnaligned | MemoryOp::ReadVolatile
        );
        let align = if matches!(op, MemoryOp::ReadUnaligned | MemoryOp::WriteUnaligned) {
            1
        } else {
            layout.align()
        };
        let mut result = None;
        if !self.indirect(element) {
            let ty = self.abi_type(element);
            if op.volatile() {
                if self.exact_abi_size(element) {
                    if read {
                        result = Some(build.load_volatile(ty, p0));
                    } else {
                        build.store_volatile(ty, p1, p0);
                    }
                } else {
                    let slot = build.object(layout.size, layout.align());
                    let addr = build.memory_address(Memory::Slot(slot));
                    if read {
                        copy_small_volatile(build, p0, addr, layout.size, (true, false));
                        result = Some(self.abi_load_slot(build, element, ty, slot));
                    } else {
                        self.abi_store_slot(build, element, ty, p1, slot);
                        copy_small_volatile(build, addr, p0, layout.size, (false, true));
                    }
                }
            } else if read {
                result = Some(self.abi_load_memory(build, element, ty, Memory::Pointer(p0), align));
            } else {
                self.abi_store_memory(build, element, ty, p1, Memory::Pointer(p0), align);
            }
        } else if op.volatile() {
            volatile_object_transfer(build, layout, read);
            return;
        } else {
            build.copy_object(layout.size, align, Memory::Pointer(p1), Memory::Pointer(p0));
        }
        build.end(End::Return(result));
    }
}

impl Lower<'_> {
    pub(super) fn memory_procedure(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
        op: MemoryOp,
    ) -> LowerResult<Procedure> {
        let (element, layout) = self.transfer_layout(signature);
        // Raw copies and swaps preserve storage even when the bits are
        // not a valid value of the pointee type. An i1 load would discard
        // the upper seven bits of a byte viewed through a bool pointer.
        let scalar = (!self.indirect(element) && self.exact_abi_size(element)).then(|| match self
            .abi_type(element)
        {
            Ty::I1 => Ty::U8,
            ty => ty,
        });
        let mut build = Builder::new(1);
        let signature = self.signature(signature)?;
        if layout.size == 0 {
            build.end(End::Return(None));
        } else {
            if op == MemoryOp::CopyNonoverlapping {
                short_copy(&mut build, layout);
            }
            match op {
                MemoryOp::Copy | MemoryOp::CopyNonoverlapping | MemoryOp::WriteBytes
                    if self.statics.libc =>
                {
                    self.bulk_memory(&mut build, layout, op)?;
                }
                MemoryOp::Copy => copy(&mut build, layout.size),
                MemoryOp::CopyNonoverlapping => copy_nonoverlapping(&mut build, layout, scalar),
                MemoryOp::WriteBytes => fill(&mut build, layout.size, false),
                MemoryOp::SwapNonoverlapping => {
                    swap_nonoverlapping(&mut build, layout.size, scalar);
                }
                _ => self.transfer(&mut build, op, element, layout),
            }
        }
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }
}

fn copy_small_volatile(
    build: &mut Builder,
    source: Operand,
    target: Operand,
    size: u64,
    volatile: (bool, bool),
) {
    for offset in 0..size {
        let index = build.int(u128::from(offset));
        copy_byte(build, source, target, index, volatile);
    }
}

fn short_raw_eq(build: &mut Builder, (left, right): (Operand, Operand), size: u64) -> Operand {
    let mut offset = 0;
    let mut equal = None;
    for (width, ty) in INTEGER_CHUNKS {
        while size - offset >= width {
            let (left, right) = if offset == 0 {
                (left, right)
            } else {
                let index = build.int(offset.into());
                (
                    build.byte_index(left, index),
                    build.byte_index(right, index),
                )
            };
            let a = build.load_memory(ty, Memory::Pointer(left));
            let b = build.load_memory(ty, Memory::Pointer(right));
            let chunk = build.cmp(Cmp::Eq, ty, a, b);
            equal = Some(equal.map_or(chunk, |prior| {
                build.binary(Binary::And, Ty::I64, prior, chunk)
            }));
            offset += width;
        }
    }
    match equal {
        Some(value) => build.convert(Convert::Trunc, Ty::I1, Ty::I64, value),
        None => build.int(1),
    }
}

fn swap_nonoverlapping(build: &mut Builder, size: u64, scalar: Option<Ty>) {
    let left = Operand::parameter(0);
    let right = Operand::parameter(1);
    if let Some(ty) = scalar {
        swap_word(build, ty, left, right);
    } else {
        let mut offset = 0;
        if size > 32 {
            offset = size & !7;
            let index = build.slot(Ty::I64);
            let zero = build.int(0);
            let limit = build.int(offset.into());
            let next = build.allocate_block();
            let tail = build.allocate_block();
            build.store(Ty::I64, zero, index);
            build.end(End::Jump(next));
            build.current = next;
            let cursor = build.load(Ty::I64, index);
            let a = build.byte_index(left, cursor);
            let b = build.byte_index(right, cursor);
            swap_word(build, Ty::I64, a, b);
            let stride = build.int(8);
            let cursor = build.binary(Binary::Add, Ty::I64, cursor, stride);
            build.store(Ty::I64, cursor, index);
            let more = build.cmp(Cmp::ULt, Ty::I64, cursor, limit);
            build.end(End::Branch(more, next, tail));
            build.current = tail;
        }
        for (width, ty) in INTEGER_CHUNKS {
            while size - offset >= width {
                let byte = build.int(offset.into());
                let a = build.byte_index(left, byte);
                let b = build.byte_index(right, byte);
                swap_word(build, ty, a, b);
                offset += width;
            }
        }
    }
    build.end(End::Return(None));
}

fn swap_word(build: &mut Builder, ty: Ty, left: Operand, right: Operand) {
    let a = build.load_memory(ty, Memory::Pointer(left));
    let b = build.load_memory(ty, Memory::Pointer(right));
    build.store_memory(ty, b, Memory::Pointer(left));
    build.store_memory(ty, a, Memory::Pointer(right));
}

fn volatile_object_transfer(build: &mut Builder, layout: Layout, read: bool) {
    // The Rust ABI passes the source in p1 and the destination in p0 for
    // both an indirect read result and an indirect write operand.
    let (width, ty) = [(8, Ty::I64), (4, Ty::U32), (2, Ty::U16)]
        .into_iter()
        .find(|&(width, _)| u64::from(layout.align()) >= width)
        .unwrap_or((1, Ty::U8));
    let cursor = build.slot(Ty::I64);
    let zero = build.int(0);
    build.store(Ty::I64, zero, cursor);
    let next = build.allocate_block();
    let step = build.allocate_block();
    let done = build.allocate_block();
    build.end(End::Jump(next));

    build.current = next;
    let index = build.load(Ty::I64, cursor);
    let count = build.int((layout.size / width).into());
    let more = build.cmp(Cmp::ULt, Ty::I64, index, count);
    build.end(End::Branch(more, step, done));

    build.current = step;
    let source = build.index(ty, Operand::parameter(1), index);
    let target = build.index(ty, Operand::parameter(0), index);
    if read {
        let value = build.load_volatile(ty, source);
        build.store_memory(ty, value, Memory::Pointer(target));
    } else {
        let value = build.load_memory(ty, Memory::Pointer(source));
        build.store_volatile(ty, value, target);
    }
    let one = build.int(1);
    let index = build.binary(Binary::Add, Ty::I64, index, one);
    build.store(Ty::I64, index, cursor);
    build.end(End::Jump(next));

    build.current = done;
    build.end(End::Return(None));
}

fn short_copy(build: &mut Builder, layout: Layout) {
    // The standard unaligned vector load reaches this helper through a
    // generic wrapper. Its count becomes constant after backend inlining.
    if 16 % layout.size == 0 {
        let count = build.int((16 / layout.size).into());
        let vector = build.cmp(Cmp::Eq, Ty::I64, Operand::parameter(2), count);
        let short = build.allocate_block();
        let other = build.allocate_block();
        build.end(End::Branch(vector, short, other));
        build.current = short;
        let value = build.load_memory(Ty::V128, Memory::Pointer(Operand::parameter(0)));
        build.store_memory(Ty::V128, value, Memory::Pointer(Operand::parameter(1)));
        build.end(End::Return(None));
        build.current = other;
    }
}

fn copy_nonoverlapping(build: &mut Builder, layout: Layout, scalar: Option<Ty>) {
    let cursor = build.slot(Ty::I64);
    let zero = build.int(0);
    build.store(Ty::I64, zero, cursor);
    let next = build.allocate_block();
    let step = build.allocate_block();
    let done = build.allocate_block();
    build.end(End::Jump(next));
    build.current = next;
    let index = build.load(Ty::I64, cursor);
    let more = build.cmp(Cmp::ULt, Ty::I64, index, Operand::parameter(2));
    build.end(End::Branch(more, step, done));
    build.current = step;
    let width = build.int(u128::from(layout.size));
    let bytes = build.binary(Binary::Mul, Ty::I64, index, width);
    let source = build.byte_index(Operand::parameter(0), bytes);
    let target = build.byte_index(Operand::parameter(1), bytes);
    if let Some(ty) = scalar {
        let value = build.load_memory(ty, Memory::Pointer(source));
        build.store_memory(ty, value, Memory::Pointer(target));
    } else {
        build.copy_object(
            layout.size,
            layout.align(),
            Memory::Pointer(source),
            Memory::Pointer(target),
        );
    }
    let one = build.int(1);
    let index = build.binary(Binary::Add, Ty::I64, index, one);
    build.store(Ty::I64, index, cursor);
    build.end(End::Jump(next));
    build.current = done;
    build.end(End::Return(None));
}

fn copy(build: &mut Builder, size: u64) {
    let source = Operand::parameter(0);
    let target = Operand::parameter(1);
    let count = Operand::parameter(2);
    let width = build.int(size.into());
    let bytes = build.binary(Binary::Mul, Ty::I64, count, width);
    copy_storage(build, (source, target), bytes, (false, false), true);
}

fn copy_storage(
    build: &mut Builder,
    (source, target): (Operand, Operand),
    bytes: Operand,
    volatile: (bool, bool),
    overlap: bool,
) {
    let zero = build.int(0);
    let one = build.int(1);
    let cursor = build.slot(Ty::I64);
    let done = build.allocate_block();
    let backward = overlap.then(|| {
        let direction = build.allocate_block();
        let forward = build.allocate_block();
        let backward = build.allocate_block();
        let empty = build.cmp(Cmp::Eq, Ty::I64, bytes, zero);
        build.end(End::Branch(empty, done, direction));
        build.current = direction;
        let reverse = build.cmp(Cmp::UGt, Ty::Ptr, target, source);
        build.end(End::Branch(reverse, backward, forward));
        build.current = forward;
        backward
    });
    build.store(Ty::I64, zero, cursor);
    let next = build.allocate_block();
    let step = build.allocate_block();
    build.end(End::Jump(next));
    build.current = next;
    let index = build.load(Ty::I64, cursor);
    let more = build.cmp(Cmp::ULt, Ty::I64, index, bytes);
    build.end(End::Branch(more, step, done));
    build.current = step;
    copy_byte(build, source, target, index, volatile);
    let index = build.binary(Binary::Add, Ty::I64, index, one);
    build.store(Ty::I64, index, cursor);
    build.end(End::Jump(next));

    if let Some(backward) = backward {
        build.current = backward;
        build.store(Ty::I64, bytes, cursor);
        let next = build.allocate_block();
        let step = build.allocate_block();
        build.end(End::Jump(next));
        build.current = next;
        let index = build.load(Ty::I64, cursor);
        let more = build.cmp(Cmp::Ne, Ty::I64, index, zero);
        build.end(End::Branch(more, step, done));
        build.current = step;
        let index = build.binary(Binary::Sub, Ty::I64, index, one);
        copy_byte(build, source, target, index, volatile);
        build.store(Ty::I64, index, cursor);
        build.end(End::Jump(next));
    }

    build.current = done;
    build.end(End::Return(None));
}

fn copy_byte(
    build: &mut Builder,
    source: Operand,
    target: Operand,
    index: Operand,
    (read, write): (bool, bool),
) {
    let source = build.byte_index(source, index);
    let target = build.byte_index(target, index);
    let value = if read {
        build.load_volatile(Ty::U8, source)
    } else {
        build.load_memory(Ty::U8, Memory::Pointer(source))
    };
    if write {
        build.store_volatile(Ty::U8, value, target);
    } else {
        build.store_memory(Ty::U8, value, Memory::Pointer(target));
    }
}

fn fill(build: &mut Builder, size: u64, volatile: bool) {
    let count = Operand::parameter(2);
    let too_large = build.int((i64::MAX as u64 / size).into());
    let invalid = build.cmp(Cmp::UGt, Ty::I64, count, too_large);
    let fault = build.allocate_block();
    let work = build.allocate_block();
    build.end(End::Branch(invalid, fault, work));
    build.current = fault;
    build.end(End::Unreachable);
    build.current = work;
    let width = build.int(size.into());
    let bytes = build.binary(Binary::Mul, Ty::I64, count, width);
    let cursor = build.slot(Ty::I64);
    let zero = build.int(0);
    build.store(Ty::I64, zero, cursor);
    let next = build.allocate_block();
    let step = build.allocate_block();
    let done = build.allocate_block();
    build.end(End::Jump(next));
    build.current = next;
    let index = build.load(Ty::I64, cursor);
    let more = build.cmp(Cmp::ULt, Ty::I64, index, bytes);
    build.end(End::Branch(more, step, done));
    build.current = step;
    let pointer = build.byte_index(Operand::parameter(0), index);
    if volatile {
        build.store_volatile(Ty::U8, Operand::parameter(1), pointer);
    } else {
        build.store_memory(Ty::U8, Operand::parameter(1), Memory::Pointer(pointer));
    }
    let one = build.int(1);
    let index = build.binary(Binary::Add, Ty::I64, index, one);
    build.store(Ty::I64, index, cursor);
    build.end(End::Jump(next));
    build.current = done;
    build.end(End::Return(None));
}
