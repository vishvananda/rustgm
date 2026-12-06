//! Variable x86 packed shuffles preserve the source bits and hardware index rules.
use super::{Binary, Convert, LaneIndex, Lower, Primitive, Selected, SimdShape, Type, TypeId, ir};
use crate::support::llvm_symbols::PackedShuffle;

impl Lower<'_, '_, '_> {
    pub(super) fn packed_shuffle_call(
        &mut self,
        shuffle: PackedShuffle,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (count, data_lane, mask_lane, storage) = match shuffle {
            PackedShuffle::Bytes128 => (16, Primitive::U8, Primitive::U8, Type::U8),
            PackedShuffle::Bytes256 => (32, Primitive::U8, Primitive::U8, Type::U8),
            PackedShuffle::Integers256 => (8, Primitive::U32, Primitive::U32, Type::U32),
            PackedShuffle::Floats256 => (8, Primitive::F32, Primitive::I32, Type::U32),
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
        let source = self.vector_address(source)?;
        let masks = self.vector_address(mask)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM packed shuffle lost its result storage")?;
        let byte_shuffle = storage == Type::U8;
        let index_mask = self
            .builder
            .integer(storage, if byte_shuffle { 15 } else { 7 })?;
        self.for_each_lane(count, |lower, lane| {
            let address = lane.address(lower, masks, storage)?;
            let mask = lower.builder.load(storage, address)?;
            let index = lower.builder.binary(Binary::And, mask, index_mask)?;
            let mut index = lower.builder.convert(Convert::Zext, Type::I64, index)?;
            if shuffle == PackedShuffle::Bytes256 {
                // Each output can select only within its own 128-bit half.
                let destination = match lane {
                    LaneIndex::Constant(index) => lower.builder.integer(Type::I64, index.into())?,
                    LaneIndex::Runtime(index) => index,
                };
                let half = lower.builder.integer(Type::I64, 16)?;
                let half = lower.builder.binary(Binary::And, destination, half)?;
                index = lower.builder.binary(Binary::Or, index, half)?;
            }
            let address = LaneIndex::Runtime(index).address(lower, source, storage)?;
            let mut value = lower.builder.load(storage, address)?;
            if byte_shuffle {
                let shift = lower.builder.integer(storage, 7)?;
                let high = lower.builder.binary(Binary::Ushr, mask, shift)?;
                let one = lower.builder.integer(storage, 1)?;
                let keep = lower.builder.binary(Binary::Sub, high, one)?;
                value = lower.builder.binary(Binary::And, value, keep)?;
            }
            let address = lane.address(lower, output, storage)?;
            lower.builder.store(value, address)
        })?;
        Ok(Selected::Object(output))
    }
}
