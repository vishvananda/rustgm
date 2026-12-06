//! Packed integer instructions use the actual stdarch lane signatures.
use super::{Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::{
    lowir::{
        asm::{self, Kind, Wide},
        vocabulary::Vector,
    },
    support::llvm_symbols::{PackedInteger, PackedIntegerOp},
};

impl Lower<'_, '_, '_> {
    pub(super) fn packed_integer_call(
        &mut self,
        operation: PackedInteger,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        use PackedIntegerOp::{
            MultiplyAddBytes, MultiplyAddWords, RoundedMultiply, SignBytes, SignDoublewords,
            SignWords, SumAbsoluteDifferences,
        };
        use Primitive::{I8, I16, I32, U8, U64};
        let (instruction, lanes) = match operation.operation {
            MultiplyAddWords => (Vector::Pmaddwd, [I16, I16, I32]),
            MultiplyAddBytes => (Vector::Pmaddubsw, [U8, I8, I16]),
            RoundedMultiply => (Vector::Pmulhrsw, [I16; 3]),
            SumAbsoluteDifferences => (Vector::Psadbw, [U8, U8, U64]),
            SignBytes => (Vector::Psignb, [I8; 3]),
            SignWords => (Vector::Psignw, [I16; 3]),
            SignDoublewords => (Vector::Psignd, [I32; 3]),
        };
        let (&[lhs_ty, rhs_ty], &[lhs, rhs]) = (parameters, inputs) else {
            return Err("LLVM packed integer operation needs its two checked inputs");
        };
        let width = if operation.wide { 256 } else { 128 };
        for (ty, primitive) in [lhs_ty, rhs_ty, result].into_iter().zip(lanes) {
            let (_, bits) = primitive.integer().ok_or("invalid packed integer lane")?;
            let expected = SimdShape::Ready {
                lane: TypeId::primitive(primitive),
                count: width / u64::from(bits),
            };
            if self.context.aggregates.simd_shape(self.context.types, ty)? != expected {
                return Err(
                    "LLVM packed integer operation differs from its actual vector signature",
                );
            }
        }
        self.packed_vector([lhs, rhs], result, instruction, operation.wide)
    }

    pub(super) fn packed_vector(
        &mut self,
        [lhs, rhs]: [ir::ValueId; 2],
        result: TypeId,
        instruction: Vector,
        wide: bool,
    ) -> Result<Selected, &'static str> {
        if !wide {
            let right = self.vector_operand(rhs)?;
            let value = self.vector_input(lhs, instruction, Some(right))?;
            return self.vector_result(value, result);
        }
        self.packed_binary(
            [lhs, rhs],
            result,
            instruction.name(),
            Kind::WideVector(Wide::Ymm),
            Kind::WideVector(Wide::Ymm),
        )
    }

    pub(super) fn packed_binary(
        &mut self,
        [lhs, rhs]: [ir::ValueId; 2],
        result: TypeId,
        instruction: &str,
        registers: Kind,
        rhs_registers: Kind,
    ) -> Result<Selected, &'static str> {
        let lhs = self.vector_address(lhs)?;
        let rhs = self.vector_address(rhs)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM packed operation lost its output storage")?;
        let lhs = self.pointer(lhs)?;
        let rhs = self.pointer(rhs)?;
        let output_pointer = self.pointer(output)?;
        let wide = registers != Kind::Vector;
        let mut draft = self.context.output.assembly()?;
        draft.binding(registers, None, !wide, true, wide)?;
        if wide {
            draft.operand(registers)?;
        }
        draft.operand(rhs_registers)?;
        if wide {
            draft.text("v")?;
        }
        draft.text(instruction)?;
        draft.text(" ")?;
        draft.operand_use(0)?;
        draft.text(", ")?;
        draft.operand_use(1)?;
        if wide {
            draft.text(", ")?;
            draft.operand_use(2)?;
        }
        let assembly = draft.finish_flags(asm::DUPLICABLE, 0, 0, false, true)?;
        let operands = if wide {
            [output_pointer, lhs, rhs]
        } else {
            [lhs, output_pointer, rhs]
        };
        self.builder.asm(assembly, &operands)?;
        Ok(Selected::Object(output))
    }
}
