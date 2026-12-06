//! SSE2 and AVX2 uniform shifts have an XMM count and a width-specific result.
use super::{Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::{
    lowir::{
        asm::{self, AssemblyId, Kind, Wide},
        program::Value,
    },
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
        let source = self.vector_address(source)?;
        let count = self.vector_address(count)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM packed shift lost its output storage")?;
        let source = self.pointer(source)?;
        let count = self.pointer(count)?;
        let target = self.pointer(output)?;
        let assembly = self.packed_shift_template(shift)?;
        let operands: [Value; 3] = if shift.wide {
            [target, source, count]
        } else {
            [source, target, count]
        };
        self.builder.asm(assembly, &operands)?;
        Ok(Selected::Object(output))
    }

    fn packed_shift_template(&mut self, shift: PackedShift) -> Result<AssemblyId, &'static str> {
        let mut draft = self.context.output.assembly()?;
        let kind = if shift.wide {
            Kind::WideVector(Wide::Ymm)
        } else {
            Kind::Vector
        };
        draft.binding(kind, None, !shift.wide, true, shift.wide)?;
        if shift.wide {
            draft.operand(kind)?;
        }
        draft.operand(Kind::Vector)?;
        if shift.wide {
            draft.text("v")?;
        }
        draft.text(match shift.operation {
            Shift::Left => "psll",
            Shift::LogicalRight => "psrl",
            Shift::ArithmeticRight => "psra",
        })?;
        draft.text(match shift.lane_bits {
            16 => "w ",
            32 => "d ",
            64 => "q ",
            _ => return Err("LLVM packed shift has no instruction suffix"),
        })?;
        draft.operand_use(0)?;
        draft.text(", ")?;
        draft.operand_use(1)?;
        if shift.wide {
            draft.text(", ")?;
            draft.operand_use(2)?;
        }
        draft.finish_flags(asm::DUPLICABLE, 0, 0, false, true)
    }
}
