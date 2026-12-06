//! SSE2 and AVX2 uniform shifts have an XMM count and a width-specific result.
use super::{Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::{
    lowir::asm::{Kind, Wide},
    support::llvm_symbols::{PackedShift, Shift},
};

impl Lower<'_, '_, '_> {
    pub(super) fn packed_shift_call(
        &mut self,
        shift: PackedShift,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let &[source, count] = parameters else {
            return Err("LLVM packed shift requires the vector and count signatures");
        };
        let lane = TypeId::primitive(match shift.lane_bits {
            16 => Primitive::I16,
            32 => Primitive::I32,
            64 => Primitive::I64,
            _ => return Err("LLVM packed shift has an invalid lane width"),
        });
        let width = if shift.wide { 256 } else { 128 };
        let shape = |ty| self.context.aggregates.simd_shape(self.context.types, ty);
        if source != result
            || shape(source)?
                != (SimdShape::Ready {
                    lane,
                    count: u64::from(width / shift.lane_bits),
                })
            || shape(count)?
                != (SimdShape::Ready {
                    lane,
                    count: u64::from(128 / shift.lane_bits),
                })
        {
            return Err("LLVM packed shift differs from its actual vector signature");
        }
        let &[source, count] = inputs else {
            return Err("LLVM packed shift requires its evaluated vector and count");
        };
        let registers = if shift.wide {
            Kind::WideVector(Wide::Ymm)
        } else {
            Kind::Vector
        };
        let instruction = match (shift.operation, shift.lane_bits) {
            (Shift::Left, 16) => "psllw",
            (Shift::Left, 32) => "pslld",
            (Shift::Left, 64) => "psllq",
            (Shift::LogicalRight, 16) => "psrlw",
            (Shift::LogicalRight, 32) => "psrld",
            (Shift::LogicalRight, 64) => "psrlq",
            (Shift::ArithmeticRight, 16) => "psraw",
            (Shift::ArithmeticRight, 32) => "psrad",
            _ => return Err("LLVM packed shift has no instruction"),
        };
        self.packed_binary(
            [source, count],
            result,
            instruction,
            registers,
            Kind::Vector,
        )
    }
}
