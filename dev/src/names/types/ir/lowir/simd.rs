use super::immediates::CheckedOperand;
use super::model::{Binary, Cmp, Convert, Unary, VectorOp};
use super::{
    BinaryOp, Body, Builder, Callee, Cast, End, Lower, Memory, Operand, Primitive, Shape, Slot, Ty,
    TypeId, ValueId, bits, primitive,
};
use super::{Missing, Result};
use crate::names::source_bindings::{FloatBits, SimdArithmetic, SimdReduction, SourceIntrinsic};
use crate::names::types::constants::{Sequence, Value as Constant};

mod mask;

pub(super) const MAX_UNROLLED_SHUFFLE: u16 = 16;
const MAX_UNROLLED_LANES: u16 = 16;

#[derive(Clone, Copy)]
enum LaneIndex {
    Immediate(u16),
    Dynamic(Operand),
}

#[derive(Clone, Copy)]
enum LaneStorage {
    Slot(Slot),
    Address(Operand),
}

impl LaneStorage {
    fn new(build: &mut Builder, slot: Slot, lanes: u16) -> Self {
        if lanes <= MAX_UNROLLED_LANES {
            Self::Slot(slot)
        } else {
            Self::Address(build.memory_address(Memory::Slot(slot)))
        }
    }

    fn lane(self, build: &mut Builder, ty: Ty, index: LaneIndex) -> Memory {
        match (self, index) {
            (Self::Slot(slot), LaneIndex::Immediate(index)) => {
                constant_lane(build, slot, u32::from(index) * (ty.width() / 8))
            }
            (Self::Address(base), LaneIndex::Dynamic(index)) => {
                Memory::Pointer(build.index(ty, base, index))
            }
            (Self::Slot(slot), LaneIndex::Dynamic(index)) => {
                let base = build.memory_address(Memory::Slot(slot));
                Memory::Pointer(build.index(ty, base, index))
            }
            (Self::Address(base), LaneIndex::Immediate(index)) => {
                let offset = u32::from(index) * (ty.width() / 8);
                if offset == 0 {
                    Memory::Pointer(base)
                } else {
                    let offset = build.int(offset.into());
                    Memory::Pointer(build.byte_index(base, offset))
                }
            }
        }
    }
}

impl Lower<'_> {
    pub(super) fn inline_simd_transmute(
        &mut self,
        (output, result): (ValueId, TypeId),
        signature: TypeId,
        input: ValueId,
        build: &mut Builder,
    ) -> bool {
        let Shape::Function { parameters, .. } = self.source.types.get(signature) else {
            unreachable!()
        };
        let source = self.source.types.lists.get(parameters)[0];
        let (Some(from), Some(to)) = (self.object_layout(source), self.object_layout(result))
        else {
            return false;
        };
        if !from.vector() || !to.vector() {
            return false;
        }
        let target = build.object(to.size, to.align());
        self.objects.insert(output, target);
        build.copy_object(
            from.size,
            from.align().min(to.align()),
            Memory::Slot(self.objects[&input]),
            Memory::Slot(target),
        );
        true
    }

    pub(super) fn simd_pointer(
        &mut self,
        (operation, lanes, pointee): (SourceIntrinsic, u16, TypeId),
        result: (ValueId, TypeId),
        args: &[ValueId],
        build: &mut Builder,
    ) -> Result<()> {
        let source = LaneStorage::Slot(self.objects[&args[0]]);
        let target = LaneStorage::Slot(self.simd_result(result, build)?);
        let (from, to) = match operation {
            SourceIntrinsic::SimdExposeProvenance => (Ty::Ptr, Ty::I64),
            SourceIntrinsic::SimdWithExposedProvenance => (Ty::I64, Ty::Ptr),
            _ => (Ty::Ptr, Ty::Ptr),
        };
        let offset = if operation == SourceIntrinsic::SimdArithOffset {
            let offsets = LaneStorage::Slot(self.objects[&args[1]]);
            Some((
                offsets,
                self.layouts
                    .get(pointee)
                    .ok_or(Missing("SIMD pointee layout"))?
                    .size,
            ))
        } else {
            None
        };
        simd_lanes(build, lanes, |build, at| {
            let source = source.lane(build, from, at);
            let target = target.lane(build, to, at);
            let mut value = build.load_memory(from, source);
            if let Some((offsets, stride)) = offset {
                let offset = offsets.lane(build, Ty::I64, at);
                let offset = build.load_memory(Ty::I64, offset);
                let offset = if stride == 1 {
                    offset
                } else {
                    let bytes = build.int(stride.into());
                    build.binary(Binary::Mul, Ty::I64, offset, bytes)
                };
                value = build.byte_index(value, offset);
            } else if from != to {
                value = build.copy(to, value);
            }
            build.store_memory(to, value, target);
            Ok(())
        })?;

        Ok(())
    }

    pub(super) fn simd_reduce(
        &mut self,
        reduction: SimdReduction,
        (lane, count): (TypeId, u16),
        inputs: &[ValueId],
        build: &mut Builder,
    ) -> Result<Operand> {
        let (ty, signed) = self.ty(lane);
        let input = self.objects[&inputs[0]];
        if let SimdReduction::Mask { all } = reduction
            && count == 16
            && ty.width() == 8
        {
            let value = build.load(Ty::V128, input);
            let bits = build.vector(VectorOp::ByteSignMask, value, None);
            let expected = build.int(if all { 65535 } else { 0 });
            let flag = build.cmp(if all { Cmp::Eq } else { Cmp::Ne }, Ty::I32, bits, expected);
            return Ok(build.convert(Convert::Trunc, Ty::I1, Ty::I64, flag));
        }
        let mask = matches!(reduction, SimdReduction::Mask { .. });
        let acc_ty = if mask { Ty::I64 } else { ty };
        let initial = if let SimdReduction::Mask { all } = reduction {
            Some(build.int(u128::from(all)))
        } else {
            inputs
                .get(1)
                .map(|&initial| self.operand(initial))
                .transpose()?
        };
        let first = u16::from(initial.is_none());
        let bytes = simd_width(ty.width())?;
        let mut apply = |build: &mut Builder, acc, value| -> Result<Operand> {
            Ok(match reduction {
                SimdReduction::Binary { operator, .. } if ty.wide_float() => {
                    self.float_binary(operator, ty, acc, value, build)?
                }
                SimdReduction::Binary { operator, .. } => {
                    build.binary(simd_binary(operator, signed), ty, acc, value)
                }
                SimdReduction::Mask { all } => {
                    let zero = build.int(0);
                    let enabled = build.cmp(Cmp::Lt, lane_storage_type(bytes), value, zero);
                    build.binary(
                        if all { Binary::And } else { Binary::Or },
                        Ty::I64,
                        acc,
                        enabled,
                    )
                }
                SimdReduction::Extremum { maximum } => {
                    let compare = match (maximum, signed) {
                        (true, true) => Cmp::Gt,
                        (true, false) => Cmp::UGt,
                        (false, true) => Cmp::Lt,
                        (false, false) => Cmp::ULt,
                    };
                    let keep = build.cmp(compare, ty, value, acc);
                    let mask = lane_mask(build, ty, keep);
                    select_lane_bits(build, ty, mask, value, acc)
                }
            })
        };
        let value = if count <= MAX_UNROLLED_LANES {
            let mut acc = initial.unwrap_or_else(|| build.load(ty, input));
            for index in first..count {
                let address = LaneStorage::Slot(input).lane(build, ty, LaneIndex::Immediate(index));
                let value = build.load_memory(ty, address);
                acc = apply(build, acc, value)?;
            }
            acc
        } else {
            let (initial, base) = if let Some(initial) = initial {
                (initial, build.memory_address(Memory::Slot(input)))
            } else {
                let value = build.load(ty, input);
                let second = constant_lane(build, input, ty.width() / 8);
                (value, build.memory_address(second))
            };
            let acc = build.slot(acc_ty);
            build.store(acc_ty, initial, acc);
            simd_lane_loop(build, count - first, |build, index| {
                let addr = build.index(ty, base, index);
                let value = build.load_memory(ty, Memory::Pointer(addr));
                let current = build.load(acc_ty, acc);
                let next = apply(build, current, value)?;
                build.store(acc_ty, next, acc);
                Ok(())
            })?;
            build.load(acc_ty, acc)
        };
        Ok(if mask {
            build.convert(Convert::Trunc, Ty::I1, Ty::I64, value)
        } else {
            value
        })
    }

    pub(super) fn simd_shuffle(
        &mut self,
        (input, output, width): (u16, u16, u8),
        (body, result, ty): (&Body, ValueId, TypeId),
        args: &[ValueId],
        build: &mut Builder,
    ) -> Result<()> {
        let lane = match width {
            1 => Ty::U8,
            2 => Ty::U16,
            4 => Ty::U32,
            _ => lane_storage_type(width),
        };
        // Bound the amount of unrolled IR independently of the actual vector size.
        if output <= MAX_UNROLLED_SHUFFLE {
            let Some(&CheckedOperand::Shuffle(indices)) = self
                .intrinsic_operands
                .get(&(body.values.first() + result.index()))
            else {
                return Err(Missing("checked SIMD shuffle operand").into());
            };
            let indices = self
                .source
                .shuffle_lanes(indices)
                .ok_or(Missing("SIMD shuffle indices"))?;
            let inputs = [self.objects[&args[0]], self.objects[&args[1]]];
            let slot = self.simd_result((result, ty), build)?;
            let width = u32::from(width);
            let input = u32::from(input);
            if input == 0 {
                return Err(Missing("SIMD shuffle input lanes").into());
            }
            for dest in 0..u32::from(output) {
                let value = match indices {
                    Sequence::Fields(fields) => *fields
                        .get(dest as usize)
                        .ok_or(Missing("SIMD shuffle input"))?,
                    Sequence::Repeat(value, _) => value,
                    Sequence::Union(..) => return Err(Missing("SIMD shuffle sequence").into()),
                };
                let index = shuffle_index(value).ok_or(Missing("SIMD shuffle index"))?;
                let from = constant_lane(
                    build,
                    *inputs
                        .get((index / input) as usize)
                        .ok_or(Missing("SIMD shuffle source"))?,
                    (index % input) * width,
                );
                let bits = build.load_memory(lane, from);
                let to = constant_lane(build, slot, dest * width);
                build.store_memory(lane, bits, to);
            }
            return Ok(());
        }
        let a = build.memory_address(Memory::Slot(self.objects[&args[0]]));
        let b = build.memory_address(Memory::Slot(self.objects[&args[1]]));
        let indices = build.memory_address(Memory::Slot(self.objects[&args[2]]));
        self.map_simd_lanes(
            output,
            (Ty::U32, lane),
            (result, ty),
            build,
            |_, build, at| {
                let index = read_lane(build, Ty::U32, indices, at);
                let index = build.convert(Convert::ZExt, Ty::I64, Ty::U32, index);
                let width = build.int(u128::from(width));
                let offset = build.binary(Binary::Mul, Ty::I64, index, width);
                let size = build.int(u128::from(input) * u128::from(lane.width() / 8));
                let first = build.cmp(Cmp::ULt, Ty::I64, offset, size);
                let left = build.allocate_block();
                let right = build.allocate_block();
                let selected = build.allocate_block();
                let value = build.slot(lane);
                build.end(End::Branch(first, left, right));
                build.current = left;
                let from_a = read_lane(build, lane, a, offset);
                build.store(lane, from_a, value);
                build.end(End::Jump(selected));
                build.current = right;
                let within_b = build.binary(Binary::Sub, Ty::I64, offset, size);
                let from_b = read_lane(build, lane, b, within_b);
                build.store(lane, from_b, value);
                build.end(End::Jump(selected));
                build.current = selected;
                build.load(lane, value)
            },
        )?;

        Ok(())
    }

    pub(super) fn simd_memory(
        &mut self,
        (operation, lanes, width, mask_width): (SourceIntrinsic, u16, u8, u8),
        (output, result): (ValueId, TypeId),
        args: &[ValueId],
        build: &mut Builder,
    ) -> Result<()> {
        let (value, pointer, mask) =
            crate::names::types::layout::simd::memory_operands(operation, args);
        let value = self.objects[&value];
        let pointers = if operation.simd_masked_memory() {
            LaneStorage::Address(self.operand(pointer)?)
        } else {
            LaneStorage::Slot(self.objects[&pointer])
        };
        let masks = LaneStorage::Slot(self.objects[&mask]);
        let writes = operation.simd_writes();
        let value = if writes {
            value
        } else {
            let layout = self
                .object_layout(result)
                .ok_or(Missing("SIMD result layout"))?;
            let slot = build.object(layout.size, layout.align());
            self.objects.insert(output, slot);
            build.copy_object(
                layout.size,
                layout.align(),
                Memory::Slot(value),
                Memory::Slot(slot),
            );
            slot
        };
        let value = LaneStorage::Slot(value);
        let lane_ty = lane_storage_type(width);
        let mask_ty = lane_storage_type(mask_width);
        simd_lanes(build, lanes, |build, at| {
            let mask = masks.lane(build, mask_ty, at);
            let mask = build.load_memory(mask_ty, mask);
            let zero = build.int(0);
            let enabled = build.cmp(Cmp::Ne, mask_ty, mask, zero);
            let access = build.allocate_block();
            let next = build.allocate_block();
            build.end(End::Branch(enabled, access, next));
            build.current = access;
            let target_type = match pointers {
                LaneStorage::Address(_) => pointers.lane(build, lane_ty, at),
                LaneStorage::Slot(_) => {
                    let pointer = pointers.lane(build, Ty::Ptr, at);
                    Memory::Pointer(build.load_memory(Ty::Ptr, pointer))
                }
            };
            let lane = value.lane(build, lane_ty, at);
            let (from, to) = if writes {
                (lane, target_type)
            } else {
                (target_type, lane)
            };
            let bits = build.load_memory(lane_ty, from);
            build.store_memory(lane_ty, bits, to);
            build.end(End::Jump(next));
            build.current = next;
            Ok(())
        })?;

        Ok(())
    }

    pub(super) fn simd_arithmetic(
        &mut self,
        operation: SimdArithmetic,
        (lane, lanes): (TypeId, u16),
        result: (ValueId, TypeId),
        inputs: &[ValueId],
        build: &mut Builder,
    ) -> Result<()> {
        let (ty, signed) = self.ty(lane);
        let float_abs = ty.is_float() && matches!(operation, SimdArithmetic::Absolute);
        let negate_bits = ty.wide_float() && matches!(operation, SimdArithmetic::Negate);
        let ty = if float_abs || negate_bits {
            match ty.width() {
                32 => Ty::U32,
                width => lane_storage_type(simd_width(width)?),
            }
        } else if matches!(ty, Ty::U8 | Ty::U16 | Ty::U32) {
            lane_storage_type(simd_width(ty.width())?)
        } else {
            ty
        };
        let target = self.simd_result(result, build)?;
        let output_first = matches!(
            operation,
            SimdArithmetic::Negate | SimdArithmetic::Absolute | SimdArithmetic::Bits(_)
        );
        let preindex = !matches!(
            operation,
            SimdArithmetic::Funnel { .. }
                | SimdArithmetic::Float(_)
                | SimdArithmetic::Extremum { .. }
        );
        let storage = [0, 1, 2].map(|i| {
            inputs
                .get(i)
                .map(|id| LaneStorage::new(build, self.objects[id], lanes))
        });
        let target = LaneStorage::new(build, target, lanes);
        simd_lanes(build, lanes, |build, at| {
            let (values, destination) = if preindex {
                let addresses = storage.map(|slot| slot.map(|slot| slot.lane(build, ty, at)));
                let destination = output_first.then(|| target.lane(build, ty, at));
                (
                    addresses.map(|place| place.map(|place| build.load_memory(ty, place))),
                    destination,
                )
            } else {
                (
                    storage.map(|slot| {
                        slot.map(|slot| {
                            let place = slot.lane(build, ty, at);
                            build.load_memory(ty, place)
                        })
                    }),
                    None,
                )
            };
            let value =
                self.arithmetic_lane(build, operation, (ty, signed, negate_bits), values)?;
            let destination = destination.unwrap_or_else(|| target.lane(build, ty, at));
            build.store_memory(ty, value, destination);
            Ok(())
        })?;

        Ok(())
    }

    fn arithmetic_lane(
        &mut self,
        build: &mut Builder,
        operation: SimdArithmetic,
        (ty, signed, negate_bits): (Ty, bool, bool),
        values: [Option<Operand>; 3],
    ) -> Result<Operand> {
        let [a, b, c] = values;
        let a = a.ok_or(Missing("first SIMD operand"))?;
        let b = b.ok_or(Missing("second SIMD operand"));
        Ok(match operation {
            SimdArithmetic::Binary(op) if ty.wide_float() => {
                self.float_binary(op, ty, a, b?, build)?
            }
            SimdArithmetic::Binary(BinaryOp::Rem) if ty.is_float() => {
                let (symbol, signature) = self.remainder(ty)?;
                build
                    .call(Callee::Direct(symbol), signature, ty, [a, b?])
                    .ok_or(Missing("SIMD remainder result"))?
            }
            SimdArithmetic::Binary(op) => build.binary(simd_binary(op, signed), ty, a, b?),
            SimdArithmetic::Negate if !negate_bits => build.unary(Unary::Neg, ty, a),
            SimdArithmetic::Negate | SimdArithmetic::Absolute => {
                let sign_bit = 1u128 << (ty.width() - 1);
                let (operation, bits) = if matches!(operation, SimdArithmetic::Negate) {
                    (Binary::Xor, sign_bit)
                } else {
                    (Binary::And, sign_bit - 1)
                };
                let bits = build.int(bits);
                build.binary(operation, ty, a, bits)
            }
            SimdArithmetic::Extremum { maximum } if ty.wide_float() => build.float_bits(
                FloatBits::Extremum {
                    maximum,
                    propagate_nan: false,
                },
                ty.float_kind().ok_or(Missing("SIMD floating point lane"))?,
                &[a, b?],
            )?,
            SimdArithmetic::Extremum { maximum } => float_extremum(build, ty, maximum, a, b?),
            SimdArithmetic::Saturating { add } => saturating_lane(build, add, ty, signed, a, b?),
            SimdArithmetic::Bits(operation) => bits::lower_simd(build, operation, ty, a),
            SimdArithmetic::Float(operation) => {
                let kind = ty.float_kind().ok_or(Missing("SIMD floating point lane"))?;
                if let Some(c) = c {
                    self.float_math(operation, kind, &[a, b?, c], build)?
                } else {
                    self.float_math(operation, kind, &[a], build)?
                }
            }
            SimdArithmetic::Funnel { left } => funnel_shift(
                build,
                ty,
                left,
                a,
                b?,
                c.ok_or(Missing("third SIMD operand"))?,
            ),
            SimdArithmetic::CarrylessMultiply => carryless_multiply(build, ty, a, b?),
        })
    }
    pub(super) fn simd_compare(
        &mut self,
        operation: BinaryOp,
        (lanes, from, to): (u16, Primitive, Primitive),
        result: (ValueId, TypeId),
        inputs: &[ValueId],
        build: &mut Builder,
    ) -> Result<()> {
        let (from, signed) = primitive(from).ok_or(Missing("SIMD input lane type"))?;
        let (to, _) = primitive(to).ok_or(Missing("SIMD output lane type"))?;
        if lanes == 16
            && from.width() == 8
            && to.width() == 8
            && (matches!(operation, BinaryOp::Eq)
                || signed && matches!(operation, BinaryOp::Lt | BinaryOp::Gt))
        {
            let a = build.load(Ty::V128, self.objects[&inputs[0]]);
            let b = build.load(Ty::V128, self.objects[&inputs[1]]);
            let bytes = match operation {
                BinaryOp::Eq => build.vector(VectorOp::CompareEqualBytes, a, Some(b)),
                BinaryOp::Lt => build.vector(VectorOp::CompareGreaterBytes, b, Some(a)),
                _ => build.vector(VectorOp::CompareGreaterBytes, a, Some(b)),
            };
            let target = self.simd_result(result, build)?;
            build.store(Ty::V128, bytes, target);
            return Ok(());
        }
        let compare =
            super::scalar::comparison(operation, signed).ok_or(Missing("SIMD comparison"))?;
        let a = LaneStorage::new(build, self.objects[&inputs[0]], lanes);
        let b = LaneStorage::new(build, self.objects[&inputs[1]], lanes);
        let target = self.simd_result(result, build)?;
        let target = LaneStorage::new(build, target, lanes);
        simd_lanes(build, lanes, |build, at| {
            let left = a.lane(build, from, at);
            let right = b.lane(build, from, at);
            let a = build.load_memory(from, left);
            let b = build.load_memory(from, right);
            let flag = if from.wide_float() {
                let flag = self.float_binary(operation, from, a, b, build)?;
                build.convert(Convert::ZExt, Ty::I64, Ty::I1, flag)
            } else {
                build.cmp(compare, from, a, b)
            };
            let value = lane_mask(build, to, flag);
            let target = target.lane(build, to, at);
            build.store_memory(to, value, target);
            Ok(())
        })?;

        Ok(())
    }

    pub(super) fn simd_cast(
        &mut self,
        operation: SourceIntrinsic,
        (lanes, from, to): (u16, Primitive, Primitive),
        result: (ValueId, TypeId),
        input: ValueId,
        build: &mut Builder,
    ) -> Result<()> {
        let from = primitive(from).ok_or(Missing("SIMD input lane type"))?;
        let to = primitive(to).ok_or(Missing("SIMD output lane type"))?;
        let kind = match (from.0.is_float(), to.0.is_float()) {
            (true, true) => Cast::FloatToFloat,
            (true, false) => Cast::FloatToInteger,
            (false, true) => Cast::IntegerToFloat,
            (false, false) => Cast::IntegerToInteger,
        };
        let input = LaneStorage::new(build, self.objects[&input], lanes);
        let target = self.simd_result(result, build)?;
        let target = LaneStorage::new(build, target, lanes);
        simd_lanes(build, lanes, |build, at| {
            let input = input.lane(build, from.0, at);
            let target = target.lane(build, to.0, at);
            let value = build.load_memory(from.0, input);
            let value = if matches!(kind, Cast::FloatToInteger) {
                self.float_to_integer(
                    from.0,
                    to,
                    value,
                    operation == SourceIntrinsic::SimdCast,
                    build,
                )?
            } else if from.0.wide_float() || to.0.wide_float() {
                self.float_cast(kind, from, to, value, build)?
            } else if matches!(kind, Cast::IntegerToInteger)
                && from.0 != to.0
                && from.0.width() == to.0.width()
            {
                build.copy(to.0, value)
            } else {
                build.scalar_cast(kind, to, from, value)
            };
            build.store_memory(to.0, value, target);
            Ok(())
        })?;

        Ok(())
    }

    fn simd_result(
        &mut self,
        (output, result): (ValueId, TypeId),
        build: &mut Builder,
    ) -> Result<Slot> {
        let layout = self
            .object_layout(result)
            .ok_or(Missing("SIMD result layout"))?;
        let slot = build.object(layout.size, layout.align());
        self.objects.insert(output, slot);
        Ok(slot)
    }

    fn map_simd_lanes(
        &mut self,
        lanes: u16,
        (from, to): (Ty, Ty),
        (output, result): (ValueId, TypeId),
        build: &mut Builder,
        mut lane: impl FnMut(&mut Self, &mut Builder, Operand) -> Operand,
    ) -> Result<()> {
        let result = self.simd_result((output, result), build)?;
        let result = build.memory_address(Memory::Slot(result));
        for_simd_lanes(build, 0..lanes, from.width() / 8, |build, at| {
            let value = lane(self, build, at);
            let dst_offset = scale_simd_offset(build, from, to, at);
            let dst = build.byte_index(result, dst_offset);
            build.store_memory(to, value, Memory::Pointer(dst));
        });

        Ok(())
    }

    pub(super) fn simd_lane(
        &mut self,
        operation: SourceIntrinsic,
        lanes: u16,
        (body, output, result): (&Body, ValueId, TypeId),
        inputs: &[ValueId],
        build: &mut Builder,
    ) -> Result<Option<Operand>> {
        use SourceIntrinsic::{SimdInsert, SimdInsertDyn, SimdSplat};
        if operation == SimdSplat {
            let lane = self.ty(self.source.model.value(body, inputs[0]).ty).0;
            let slot = self.simd_result((output, result), build)?;
            let value = self.operand(inputs[0])?;
            if lanes == 16 && lane.width() == 8 {
                // Repeat the low byte in both halves, including for negative i8.
                let byte = build.convert(Convert::ZExt, Ty::I64, lane, value);
                let ones = build.int(0x0101_0101_0101_0101);
                let word = build.binary(Binary::Mul, Ty::I64, byte, ones);
                let half = build.vector(VectorOp::FromI64, word, None);
                let vector = build.vector(VectorOp::UnpackLowI64, half, Some(half));
                build.store(Ty::V128, vector, slot);
                return Ok(None);
            }
            let target = LaneStorage::new(build, slot, lanes);
            simd_lanes(build, lanes, |build, at| {
                let address = target.lane(build, lane, at);
                build.store_memory(lane, value, address);
                Ok(())
            })?;
            return Ok(None);
        }

        let input = self.objects[&inputs[0]];
        let insert = matches!(operation, SimdInsert | SimdInsertDyn);
        let (slot, lane) = if insert {
            let layout = self
                .object_layout(result)
                .ok_or(Missing("SIMD result layout"))?;
            let slot = build.object(layout.size, layout.align());
            self.objects.insert(output, slot);
            build.copy_object(
                layout.size,
                layout.align(),
                Memory::Slot(input),
                Memory::Slot(slot),
            );
            (slot, self.ty(self.source.model.value(body, inputs[2]).ty).0)
        } else {
            (input, self.ty(result).0)
        };
        let width = lane.width() / 8;
        let address = if operation.simd_immediate().is_some() {
            let Some(&CheckedOperand::Lane(index)) = self
                .intrinsic_operands
                .get(&(body.values.first() + output.index()))
            else {
                return Err(Missing("checked SIMD lane operand").into());
            };
            constant_lane(build, slot, index * width)
        } else {
            let index = self.operand(inputs[1])?;
            let index = build.convert(Convert::ZExt, Ty::I64, Ty::U32, index);
            let offset = if width == 1 {
                index
            } else {
                let width = build.int(width.into());
                build.binary(Binary::Mul, Ty::I64, index, width)
            };
            let start = build.memory_address(Memory::Slot(slot));
            Memory::Pointer(build.byte_index(start, offset))
        };
        Ok(if insert {
            build.store_memory(lane, self.operand(inputs[2])?, address);
            None
        } else {
            Some(build.load_memory(lane, address))
        })
    }
}

pub(super) fn shuffle_index(value: Constant) -> Option<u32> {
    match value {
        Constant::Scalar(bits) => u32::try_from(u128::from_ne_bytes(bits)).ok(),
        _ => None,
    }
}

fn constant_lane(build: &mut Builder, slot: Slot, offset: u32) -> Memory {
    if offset == 0 {
        Memory::Slot(slot)
    } else {
        let start = build.memory_address(Memory::Slot(slot));
        let offset = build.int(u128::from(offset));
        Memory::Pointer(build.byte_index(start, offset))
    }
}

fn simd_lanes(
    build: &mut Builder,
    count: u16,
    mut lane: impl FnMut(&mut Builder, LaneIndex) -> Result<()>,
) -> Result<()> {
    if count <= MAX_UNROLLED_LANES {
        for index in 0..count {
            lane(build, LaneIndex::Immediate(index))?;
        }
    } else {
        simd_lane_loop(build, count, |build, index| {
            lane(build, LaneIndex::Dynamic(index))
        })?;
    }

    Ok(())
}

fn simd_lane_loop(
    build: &mut Builder,
    count: u16,
    lane: impl FnOnce(&mut Builder, Operand) -> Result<()>,
) -> Result<()> {
    let index = build.slot(Ty::I64);
    let zero = build.int(0);
    build.store(Ty::I64, zero, index);
    let test = build.allocate_block();
    let each = build.allocate_block();
    let done = build.allocate_block();
    build.end(End::Jump(test));
    build.current = test;
    let at = build.load(Ty::I64, index);
    let count = build.int(count.into());
    let more = build.cmp(Cmp::ULt, Ty::I64, at, count);
    build.end(End::Branch(more, each, done));
    build.current = each;
    lane(build, at)?;
    let one = build.int(1);
    let next = build.binary(Binary::Add, Ty::I64, at, one);
    build.store(Ty::I64, next, index);
    build.end(End::Jump(test));
    build.current = done;

    Ok(())
}

fn read_lane(build: &mut Builder, ty: Ty, base: Operand, offset: Operand) -> Operand {
    let address = build.byte_index(base, offset);
    build.load_memory(ty, Memory::Pointer(address))
}

fn simd_width(bits: u32) -> Result<u8> {
    u8::try_from(bits / 8).map_err(|_| Missing("SIMD lane byte width").into())
}
fn lane_storage_type(width: u8) -> Ty {
    match width {
        1 => Ty::I8,
        2 => Ty::I16,
        4 => Ty::I32,
        8 => Ty::I64,
        16 => Ty::I128,
        _ => unreachable!(),
    }
}

fn scale_simd_offset(build: &mut Builder, from: Ty, to: Ty, at: Operand) -> Operand {
    use std::cmp::Ordering::{Equal, Greater, Less};
    match to.width().cmp(&from.width()) {
        Equal => at,
        Greater => {
            let ratio = build.int(u128::from(to.width() / from.width()));
            build.binary(Binary::Mul, Ty::I64, at, ratio)
        }
        Less => {
            let shift = build.int(u128::from((from.width() / to.width()).trailing_zeros()));
            build.binary(Binary::UShr, Ty::I64, at, shift)
        }
    }
}

fn for_simd_lanes(
    build: &mut Builder,
    lanes: std::ops::Range<u16>,
    width: u32,
    mut lane: impl FnMut(&mut Builder, Operand),
) {
    if lanes.is_empty() {
        return;
    }
    let offset = build.slot(Ty::I64);
    let start = build.int(u128::from(lanes.start) * u128::from(width));
    build.store(Ty::I64, start, offset);
    let each = build.allocate_block();
    let done = build.allocate_block();
    build.end(End::Jump(each));
    build.current = each;
    let at = build.load(Ty::I64, offset);
    lane(build, at);
    let stride = build.int(width.into());
    let next = build.binary(Binary::Add, Ty::I64, at, stride);
    build.store(Ty::I64, next, offset);
    let limit = build.int(u128::from(lanes.end) * u128::from(width));
    let more = build.cmp(Cmp::ULt, Ty::I64, next, limit);
    build.end(End::Branch(more, each, done));
    build.current = done;
}

fn float_extremum(build: &mut Builder, ty: Ty, maximum: bool, a: Operand, b: Operand) -> Operand {
    let result = build.slot(ty);
    let scratch = build.slot(ty);
    let left_number = build.allocate_block();
    let both_numbers = build.allocate_block();
    let equal = build.allocate_block();
    let unequal = build.allocate_block();
    let left = build.allocate_block();
    let right = build.allocate_block();
    let done = build.allocate_block();
    let a_nan = build.cmp(Cmp::Ne, ty, a, a);
    let b_nan = build.cmp(Cmp::Ne, ty, b, b);
    build.end(End::Branch(a_nan, right, left_number));
    build.current = left_number;
    build.end(End::Branch(b_nan, left, both_numbers));
    build.current = both_numbers;
    let same = build.cmp(Cmp::Eq, ty, a, b);
    build.end(End::Branch(same, equal, unequal));

    // Equal numeric values have identical bits except for the sign of zero.
    build.current = equal;
    build.store(ty, a, result);
    build.store(ty, b, scratch);
    let bits = if ty == Ty::F32 { Ty::U32 } else { Ty::I64 };
    let a_bits = build.load(bits, result);
    let b_bits = build.load(bits, scratch);
    let value = build.binary(
        if maximum { Binary::And } else { Binary::Or },
        bits,
        a_bits,
        b_bits,
    );
    build.store(bits, value, result);
    build.end(End::Jump(done));

    build.current = unequal;
    let flag = build.cmp(if maximum { Cmp::Gt } else { Cmp::Lt }, ty, a, b);
    build.end(End::Branch(flag, left, right));
    build.current = left;
    build.store(ty, a, result);
    build.end(End::Jump(done));
    build.current = right;
    build.store(ty, b, result);
    build.end(End::Jump(done));
    build.current = done;
    build.load(ty, result)
}

pub(super) fn choose_lane(
    build: &mut Builder,
    ty: Ty,
    choose_left: Operand,
    a: Operand,
    b: Operand,
) -> Operand {
    let result = build.slot(ty);
    let left = build.allocate_block();
    let right = build.allocate_block();
    let done = build.allocate_block();
    build.end(End::Branch(choose_left, left, right));
    build.current = left;
    build.store(ty, a, result);
    build.end(End::Jump(done));
    build.current = right;
    build.store(ty, b, result);
    build.end(End::Jump(done));
    build.current = done;
    build.load(ty, result)
}

pub(super) fn saturating_add_sub(
    build: &mut Builder,
    (add, ty, signed): (bool, Ty, bool),
    a: Operand,
    b: Operand,
) -> Operand {
    let (result, overflow) = build.overflowing_add_sub((add, ty, signed), a, b);
    let limit = if signed {
        let shift = build.int(u128::from(ty.width() - 1));
        let sign = build.binary(Binary::Shr, ty, a, shift);
        let max = build.int((1u128 << (ty.width() - 1)) - 1);
        build.binary(Binary::Xor, ty, max, sign)
    } else {
        build.int(if add {
            u128::MAX >> (128 - ty.width())
        } else {
            0
        })
    };
    let mask = lane_mask(build, ty, overflow);
    let change = build.binary(Binary::Xor, ty, result, limit);
    let change = build.binary(Binary::And, ty, change, mask);
    build.binary(Binary::Xor, ty, result, change)
}

fn saturating_lane(
    build: &mut Builder,
    add: bool,
    ty: Ty,
    signed: bool,
    a: Operand,
    b: Operand,
) -> Operand {
    let (result, overflow) = build.overflowing_add_sub((add, ty, signed), a, b);
    let zero = build.int(0);
    let overflow = build.scalar_cast(
        Cast::IntegerToInteger,
        (ty, false),
        (Ty::I64, false),
        overflow,
    );
    let mask = build.binary(Binary::Sub, ty, zero, overflow);
    let limit = if signed {
        let negative = build.cmp(Cmp::Lt, ty, a, zero);
        let extra = build.scalar_cast(
            Cast::IntegerToInteger,
            (ty, false),
            (Ty::I64, false),
            negative,
        );
        let max = build.int((1u128 << (ty.width() - 1)) - 1);
        build.binary(Binary::Add, ty, max, extra)
    } else {
        build.int(if add {
            u128::MAX >> (128 - ty.width())
        } else {
            0
        })
    };
    let change = build.binary(Binary::Xor, ty, result, limit);
    let change = build.binary(Binary::And, ty, change, mask);
    build.binary(Binary::Xor, ty, result, change)
}

fn select_lane_bits(
    build: &mut Builder,
    ty: Ty,
    mask: Operand,
    yes: Operand,
    no: Operand,
) -> Operand {
    let different = build.binary(Binary::Xor, ty, yes, no);
    let selected = build.binary(Binary::And, ty, different, mask);
    build.binary(Binary::Xor, ty, no, selected)
}

fn lane_mask(build: &mut Builder, ty: Ty, flag: Operand) -> Operand {
    let flag = build.scalar_cast(Cast::IntegerToInteger, (ty, false), (Ty::I64, false), flag);
    build.unary(Unary::Neg, ty, flag)
}

fn simd_binary(op: BinaryOp, signed: bool) -> Binary {
    match op {
        BinaryOp::Add => Binary::Add,
        BinaryOp::Sub => Binary::Sub,
        BinaryOp::Mul => Binary::Mul,
        BinaryOp::Div => {
            if signed {
                Binary::Div
            } else {
                Binary::UDiv
            }
        }
        BinaryOp::Rem => {
            if signed {
                Binary::Mod
            } else {
                Binary::UMod
            }
        }
        BinaryOp::Shl => Binary::Shl,
        BinaryOp::Shr => {
            if signed {
                Binary::Shr
            } else {
                Binary::UShr
            }
        }
        BinaryOp::BitAnd => Binary::And,
        BinaryOp::BitOr => Binary::Or,
        BinaryOp::BitXor => Binary::Xor,
        _ => unreachable!(),
    }
}

pub(super) fn funnel_shift(
    build: &mut Builder,
    ty: Ty,
    left: bool,
    a: Operand,
    b: Operand,
    shift: Operand,
) -> Operand {
    let reverse = build.unary(Unary::Neg, ty, shift);
    let mask = build.int((ty.width() - 1).into());
    let reverse = build.binary(Binary::And, ty, reverse, mask);
    let (main_op, main, cross_op, cross) = if left {
        (Binary::Shl, a, Binary::UShr, b)
    } else {
        (Binary::UShr, b, Binary::Shl, a)
    };
    let main = build.binary(main_op, ty, main, shift);
    let cross = build.binary(cross_op, ty, cross, reverse);
    // For a rotate the two inputs coincide, even at count zero.
    if a == b {
        return build.binary(Binary::Or, ty, main, cross);
    }
    // A zero shift keeps the main input and suppresses the wrapped shift.
    let zero = build.int(0);
    let has_shift = build.cmp(Cmp::Ne, ty, shift, zero);
    let cross_mask = lane_mask(build, ty, has_shift);
    let cross = build.binary(Binary::And, ty, cross, cross_mask);
    build.binary(Binary::Or, ty, main, cross)
}

fn carryless_multiply(build: &mut Builder, ty: Ty, a: Operand, b: Operand) -> Operand {
    let left = build.slot(ty);
    let right = build.slot(ty);
    let product = build.slot(ty);
    let zero = build.int(0);
    let one = build.int(1);
    build.store(ty, a, left);
    build.store(ty, b, right);
    build.store(ty, zero, product);

    let test = build.allocate_block();
    let each = build.allocate_block();
    let done = build.allocate_block();
    build.end(End::Jump(test));
    build.current = test;
    let b = build.load(ty, right);
    let more = build.cmp(Cmp::Ne, ty, b, zero);
    build.end(End::Branch(more, each, done));
    build.current = each;
    let low = build.binary(Binary::And, ty, b, one);
    let mask = build.unary(Unary::Neg, ty, low);
    let a = build.load(ty, left);
    let partial = build.binary(Binary::And, ty, a, mask);
    let old = build.load(ty, product);
    let next = build.binary(Binary::Xor, ty, old, partial);
    build.store(ty, next, product);
    let a = build.binary(Binary::Shl, ty, a, one);
    build.store(ty, a, left);
    let b = build.binary(Binary::UShr, ty, b, one);
    build.store(ty, b, right);
    build.end(End::Jump(test));
    build.current = done;
    build.load(ty, product)
}
