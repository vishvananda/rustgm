//! SSE4.1 and AVX2 select four-byte windows independently in each 128-bit half.
use super::super::Address;
use super::{
    Binary, Convert, LaneIndex, Lower, Primitive, Selected, SimdShape, Type, TypeId, Value, ir,
};

impl Lower<'_, '_, '_> {
    pub(super) fn sliding_sad_call(
        &mut self,
        wide: bool,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[a_ty, b_ty, immediate_ty], &[a, b, immediate]) = (parameters, inputs) else {
            return Err("LLVM sliding absolute differences need two vectors and their immediate");
        };
        let halves: u64 = if wide { 2 } else { 1 };
        let shape = |ty| self.context.aggregates.simd_shape(self.context.types, ty);
        let bytes = SimdShape::Ready {
            lane: TypeId::primitive(Primitive::U8),
            count: halves * 16,
        };
        let sums = SimdShape::Ready {
            lane: TypeId::primitive(Primitive::U16),
            count: halves * 8,
        };
        let immediate_primitive = if wide { Primitive::I8 } else { Primitive::U8 };
        if shape(a_ty)? != bytes
            || shape(b_ty)? != bytes
            || shape(result)? != sums
            || immediate_ty != TypeId::primitive(immediate_primitive)
        {
            return Err("LLVM sliding absolute differences differ from their actual signature");
        }
        let immediate = self
            .x86_immediate_byte(immediate)?
            .ok_or("LLVM sliding absolute differences require a constant immediate")?;
        let a = self.vector_address(a)?;
        let b = self.vector_address(b)?;
        let result = self
            .allocate(result)?
            .ok_or("LLVM sliding absolute differences lost their result storage")?;
        let zero = self.builder.integer(Type::I16, 0)?;
        let sign_bit = self.builder.integer(Type::I16, 15)?;
        for half in 0..halves {
            let selector = u64::from(immediate) >> (half * 3);
            let a_start = half * 16 + (selector & 4);
            let b_start = half * 16 + ((selector & 3) * 4);
            let fixed = [
                self.sad_byte(b, b_start)?,
                self.sad_byte(b, b_start + 1)?,
                self.sad_byte(b, b_start + 2)?,
                self.sad_byte(b, b_start + 3)?,
            ];
            for lane in 0..8 {
                let mut sum = zero;
                for (offset, right) in (0..4).zip(fixed) {
                    let left = self.sad_byte(a, a_start + lane + offset)?;
                    let difference = self.builder.binary(Binary::Sub, left, right)?;
                    let sign = self.builder.binary(Binary::Shr, difference, sign_bit)?;
                    let magnitude = self.builder.binary(Binary::Xor, difference, sign)?;
                    let magnitude = self.builder.binary(Binary::Sub, magnitude, sign)?;
                    sum = self.builder.binary(Binary::Add, sum, magnitude)?;
                }
                let target =
                    LaneIndex::Constant(half * 8 + lane).address(self, result, Type::I16)?;
                self.builder.store(sum, target)?;
            }
        }
        Ok(Selected::Object(result))
    }

    fn sad_byte(&mut self, source: Address, lane: u64) -> Result<Value, &'static str> {
        let location = LaneIndex::Constant(lane).address(self, source, Type::U8)?;
        let byte = self.builder.load(Type::U8, location)?;
        self.builder.convert(Convert::Zext, Type::I16, byte)
    }
}
