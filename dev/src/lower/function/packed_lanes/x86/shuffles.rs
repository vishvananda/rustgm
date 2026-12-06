//! Variable x86 packed shuffles preserve the source bits and hardware index rules.
use super::{Binary, Convert, LaneIndex, Lower, Primitive, Selected, SimdShape, Type, TypeId, ir};
use crate::{lowir::vocabulary::Vector, support::llvm_symbols::PackedShuffle};

impl Lower<'_, '_, '_> {
    pub(super) fn packed_shuffle_call(
        &mut self,
        shuffle: PackedShuffle,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (count, data_lane, mask_lane) = match shuffle {
            PackedShuffle::Bytes128 => (16, Primitive::U8, Primitive::U8),
            PackedShuffle::Bytes256 => (32, Primitive::U8, Primitive::U8),
            PackedShuffle::Integers256 => (8, Primitive::U32, Primitive::U32),
            PackedShuffle::Floats256 => (8, Primitive::F32, Primitive::I32),
            PackedShuffle::FloatsInHalves { doubles, wide } => {
                let (count, data, mask) = if doubles {
                    (2, Primitive::F64, Primitive::I64)
                } else {
                    (4, Primitive::F32, Primitive::I32)
                };
                (if wide { count * 2 } else { count }, data, mask)
            }
        };
        let (&[source_ty, mask_ty], &[source, mask]) = (parameters, inputs) else {
            return Err("LLVM packed shuffle needs its two checked inputs");
        };
        let types = self.context.types;
        let aggregates = self.context.aggregates;
        let shape = |lane| SimdShape::Ready {
            lane: TypeId::primitive(lane),
            count,
        };
        if source_ty != result
            || aggregates.simd_shape(types, source_ty)? != shape(data_lane)
            || aggregates.simd_shape(types, mask_ty)? != shape(mask_lane)
        {
            return Err("LLVM packed shuffle differs from its actual vector signature");
        }
        if matches!(shuffle, PackedShuffle::Bytes128 | PackedShuffle::Bytes256) {
            return self.packed_vector(
                [source, mask],
                result,
                Vector::Pshufb,
                shuffle == PackedShuffle::Bytes256,
            );
        }
        let (storage, group, selector) = match shuffle {
            // VPERMILPD reads mask bit 1. VPERMILPS reads bits 0 and 1.
            PackedShuffle::FloatsInHalves { doubles: true, .. } => (Type::I64, 2, 2),
            PackedShuffle::FloatsInHalves { doubles: false, .. } => (Type::U32, 4, 3),
            _ => (Type::U32, count, 7),
        };
        self.permute_packed_words([source, mask], result, count, (storage, group, selector))
    }

    fn permute_packed_words(
        &mut self,
        [source, mask]: [ir::ValueId; 2],
        result: TypeId,
        count: u64,
        (storage, group, selector): (Type, u64, u128),
    ) -> Result<Selected, &'static str> {
        let source = self.vector_address(source)?;
        let masks = self.vector_address(mask)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM packed shuffle lost its result storage")?;
        let index_mask = self.builder.integer(storage, selector)?;
        let byte_stride = group * u64::from(storage.bits() / 8);
        for part in 0..(count / group) {
            let offset = part * byte_stride;
            let source = source.offset(&mut self.builder, offset)?;
            let masks = masks.offset(&mut self.builder, offset)?;
            let destination = output.offset(&mut self.builder, offset)?;
            self.for_each_lane(group, |lower, lane| {
                let address = lane.address(lower, masks, storage)?;
                let mask = lower.builder.load(storage, address)?;
                let index = lower.builder.binary(Binary::And, mask, index_mask)?;
                let index = if storage == Type::I64 {
                    let one = lower.builder.integer(storage, 1)?;
                    lower.builder.binary(Binary::Shr, index, one)?
                } else {
                    lower.builder.convert(Convert::Zext, Type::I64, index)?
                };
                let address = LaneIndex::Runtime(index).address(lower, source, storage)?;
                let value = lower.builder.load(storage, address)?;
                let address = lane.address(lower, destination, storage)?;
                lower.builder.store(value, address)
            })?;
        }
        Ok(Selected::Object(output))
    }
}
