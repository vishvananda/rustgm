use super::{
    Binary, Body, Builder, Cast, Cmp, Convert, LaneIndex, LaneStorage, Lower, MAX_UNROLLED_LANES,
    Memory, Operand, Slot, SourceIntrinsic, Ty, TypeId, Unary, ValueId, VectorOp, constant_lane,
    lane_mask, lane_storage_type, select_lane_bits, simd_lane_loop, simd_lanes,
};
use super::{Missing, Result};

impl Lower<'_> {
    pub(in super::super) fn simd_mask(
        &mut self,
        (operation, lanes, width, mask_width): (SourceIntrinsic, u16, u8, u8),
        result: (ValueId, TypeId),
        (body, inputs): (&Body, &[ValueId]),
        build: &mut Builder,
    ) -> Result<Option<Operand>> {
        let lane = lane_storage_type(width);
        if operation == SourceIntrinsic::SimdBitmask {
            return self.pack_simd_mask(lanes, width, result, inputs[0], build);
        }
        let [mask, yes, no] = *inputs else {
            return Err(Missing("SIMD mask operands").into());
        };
        let yes = self.objects[&yes];
        let no = self.objects[&no];
        let target = self.simd_result(result, build)?;
        let packed = operation == SourceIntrinsic::SimdSelectBitmask;
        if !packed && mask_width == width && u32::from(width) * u32::from(lanes) == 16 {
            let mask = *self.objects.get(&mask).ok_or(Missing("SIMD vector mask"))?;
            select_vector(build, mask, yes, no, target);
            return Ok(None);
        }
        let mask_slot = self.objects.get(&mask).copied();
        let mask_scalar = self.values[mask.index()];
        let mask_ty = if packed && mask_slot.is_none() {
            self.ty(self.source.model.value(body, mask).ty).0
        } else {
            lane_storage_type(mask_width.max(1))
        };
        let mask = mask_slot.map(|slot| LaneStorage::new(build, slot, lanes));
        let yes = LaneStorage::new(build, yes, lanes);
        let no = LaneStorage::new(build, no, lanes);
        let target = LaneStorage::new(build, target, lanes);
        let mut last_byte = None;
        simd_lanes(build, lanes, |build, at| {
            let flag = if !packed {
                let address = mask
                    .ok_or(Missing("SIMD mask storage"))?
                    .lane(build, mask_ty, at);
                let value = build.load_memory(mask_ty, address);
                build.scalar_cast(Cast::IntegerToInteger, (lane, true), (mask_ty, true), value)
            } else if let LaneIndex::Immediate(i) = at {
                let (ty, value, bit) = if let Some(mask) = mask_scalar {
                    (mask_ty, mask, i)
                } else {
                    let byte = i / 8;
                    let value = match last_byte {
                        Some((prev, value)) if prev == byte => value,
                        _ => {
                            let address = mask.ok_or(Missing("SIMD mask storage"))?.lane(
                                build,
                                Ty::U8,
                                LaneIndex::Immediate(byte),
                            );
                            let value = build.load_memory(Ty::U8, address);
                            last_byte = Some((byte, value));
                            value
                        }
                    };
                    (Ty::U8, value, i % 8)
                };
                let bit = build.int(1u128 << bit);
                let bit = build.binary(Binary::And, ty, value, bit);
                let zero = build.int(0);
                let flag = build.cmp(Cmp::Ne, ty, bit, zero);
                lane_mask(build, lane, flag)
            } else {
                let LaneIndex::Dynamic(i) = at else {
                    unreachable!()
                };
                let (value, ty, bit) = if let Some(value) = mask_scalar {
                    (value, mask_ty, i)
                } else {
                    let three = build.int(3);
                    let byte = build.binary(Binary::UShr, Ty::I64, i, three);
                    let address = mask.ok_or(Missing("SIMD mask storage"))?.lane(
                        build,
                        Ty::U8,
                        LaneIndex::Dynamic(byte),
                    );
                    let value = build.load_memory(Ty::U8, address);
                    let seven = build.int(7);
                    let bit = build.binary(Binary::And, Ty::I64, i, seven);
                    (value, Ty::U8, bit)
                };
                let bit =
                    build.scalar_cast(Cast::IntegerToInteger, (ty, false), (Ty::I64, false), bit);
                let value = build.binary(Binary::UShr, ty, value, bit);
                let one = build.int(1);
                let value = build.binary(Binary::And, ty, value, one);
                let flag =
                    build.scalar_cast(Cast::IntegerToInteger, (lane, false), (ty, false), value);
                build.unary(Unary::Neg, lane, flag)
            };
            let yes = yes.lane(build, lane, at);
            let no = no.lane(build, lane, at);
            let yes = build.load_memory(lane, yes);
            let no = build.load_memory(lane, no);
            let value = select_lane_bits(build, lane, flag, yes, no);
            let target = target.lane(build, lane, at);
            build.store_memory(lane, value, target);
            Ok(())
        })?;
        Ok(None)
    }

    fn pack_simd_mask(
        &mut self,
        lanes: u16,
        width: u8,
        (output, result): (ValueId, TypeId),
        input: ValueId,
        build: &mut Builder,
    ) -> Result<Option<Operand>> {
        let input = self.objects[&input];
        let zero = build.int(0);
        if self.object_layout(result).is_none() {
            let ty = self.ty(result).0;
            if lanes == 16 && width == 1 && matches!(ty, Ty::I16 | Ty::U16) {
                let value = build.load(Ty::V128, input);
                let bits = build.vector(VectorOp::ByteSignMask, value, None);
                return Ok(Some(build.convert(Convert::Trunc, ty, Ty::I32, bits)));
            }
            let mut packed = zero;
            for lane in 0..lanes {
                let address = constant_lane(build, input, u32::from(lane) * u32::from(width));
                packed = pack_bit(build, ty, lane, packed, address);
            }
            return Ok(Some(packed));
        }

        let target = self.simd_result((output, result), build)?;
        let bytes = lanes.div_ceil(8);
        if lanes <= MAX_UNROLLED_LANES {
            for byte in 0..bytes {
                let mut packed = zero;
                for bit in 0..8.min(lanes - byte * 8) {
                    let offset = u32::from(byte * 8 + bit) * u32::from(width);
                    let address = constant_lane(build, input, offset);
                    packed = pack_bit(build, Ty::U8, bit, packed, address);
                }
                let address = constant_lane(build, target, byte.into());
                build.store_memory(Ty::U8, packed, address);
            }
            return Ok(None);
        }

        let source = build.memory_address(Memory::Slot(input));
        let output = build.memory_address(Memory::Slot(target));
        simd_lane_loop(build, lanes / 8, |build, byte| {
            let stride = build.int(u128::from(width) * 8);
            let offset = build.binary(Binary::Mul, Ty::I64, byte, stride);
            let source = build.byte_index(source, offset);
            let source = LaneStorage::Address(source);
            let mut packed = zero;
            for bit in 0..8 {
                let offset = u16::from(width) * bit;
                let address = source.lane(build, Ty::U8, LaneIndex::Immediate(offset));
                packed = pack_bit(build, Ty::U8, bit, packed, address);
            }
            let address = build.byte_index(output, byte);
            build.store_memory(Ty::U8, packed, Memory::Pointer(address));
            Ok(())
        })?;
        if !lanes.is_multiple_of(8) {
            let mut packed = zero;
            for bit in 0..lanes % 8 {
                let offset = u32::from(lanes / 8 * 8 + bit) * u32::from(width);
                let address = constant_lane(build, input, offset);
                packed = pack_bit(build, Ty::U8, bit, packed, address);
            }
            let address = constant_lane(build, target, u32::from(bytes - 1));
            build.store_memory(Ty::U8, packed, address);
        }
        Ok(None)
    }
}

fn select_vector(build: &mut Builder, mask: Slot, yes: Slot, no: Slot, target: Slot) {
    let mask = build.load(Ty::V128, mask);
    let yes = build.load(Ty::V128, yes);
    let no = build.load(Ty::V128, no);
    let zero = build.int(0);
    let zero = build.vector(VectorOp::FromI32, zero, None);
    let inverse = build.vector(VectorOp::CompareEqualBytes, mask, Some(zero));
    let yes = build.vector(VectorOp::And, yes, Some(mask));
    let no = build.vector(VectorOp::And, no, Some(inverse));
    let result = build.vector(VectorOp::Or, yes, Some(no));
    build.store(Ty::V128, result, target);
}

fn pack_bit(build: &mut Builder, ty: Ty, lane: u16, acc: Operand, address: Memory) -> Operand {
    let value = build.load_memory(Ty::U8, address);
    let one = build.int(1);
    let value = build.binary(Binary::And, Ty::U8, value, one);
    let value = build.scalar_cast(Cast::IntegerToInteger, (ty, false), (Ty::U8, false), value);
    let shift = build.int(lane.into());
    let bit = build.binary(Binary::Shl, ty, value, shift);
    build.binary(Binary::Or, ty, acc, bit)
}
