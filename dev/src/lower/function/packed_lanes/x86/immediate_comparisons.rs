//! x86 immediate comparisons preserve NaN predicates and scalar upper lanes.
use super::{Lower, Primitive, Selected, SimdShape, Type, TypeId, ir};
use crate::{
    lowir::{
        asm::{self, Kind, Wide},
        vocabulary::Vector,
    },
    support::llvm_symbols::FloatingCompare,
};

impl Lower<'_, '_, '_> {
    pub(super) fn floating_compare_call(
        &mut self,
        compare: FloatingCompare,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[left_ty, right_ty, imm_ty], &[left, right, imm]) = (parameters, inputs) else {
            return Err("LLVM floating comparison needs two checked vectors and an immediate");
        };
        let (lane, count) = if compare.doubles {
            (Primitive::F64, 2)
        } else {
            (Primitive::F32, 4)
        };
        let immediate_type = if compare.wide {
            Primitive::U8
        } else {
            Primitive::I8
        };
        let expected = SimdShape::Ready {
            lane: TypeId::primitive(lane),
            count: if compare.wide { count * 2 } else { count },
        };
        if left_ty != result
            || right_ty != result
            || imm_ty != TypeId::primitive(immediate_type)
            || self
                .context
                .aggregates
                .simd_shape(self.context.types, result)?
                != expected
        {
            return Err("LLVM floating comparison differs from its actual vector signature");
        }
        let predicate = self
            .x86_immediate_byte(imm)?
            .filter(|&value| value < 32)
            .ok_or("LLVM floating comparison requires an immediate predicate from 0 to 31")?;
        let operation = match (compare.doubles, compare.scalar) {
            (false, false) => Vector::Cmpps,
            (false, true) => Vector::Cmpss,
            (true, false) => Vector::Cmppd,
            (true, true) => Vector::Cmpsd,
        };
        if !compare.wide && predicate < 8 {
            let left = self.vector_operand(left)?;
            let right = self.vector_operand(right)?;
            let compared = self
                .builder
                .vector(operation, left, Some(right), predicate)?;
            return self.vector_result(compared, result);
        }
        let registers = if compare.wide {
            Kind::WideVector(Wide::Ymm)
        } else {
            Kind::Vector
        };
        self.compare_avx([left, right], result, operation, registers, predicate)
    }

    fn compare_avx(
        &mut self,
        [left, right]: [ir::ValueId; 2],
        result: TypeId,
        instruction: Vector,
        registers: Kind,
        predicate: u8,
    ) -> Result<Selected, &'static str> {
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM AVX comparison lost its output storage")?;
        let operands = [
            self.pointer(output)?,
            self.pointer(left)?,
            self.pointer(right)?,
            self.builder.integer(Type::I128, u128::from(predicate))?,
        ];
        let mut draft = self.context.output.assembly()?;
        draft.binding(registers, None, false, true, true)?;
        draft.operand(registers)?;
        draft.operand(registers)?;
        draft.operand(Kind::Immediate)?;
        draft.text("v")?;
        draft.text(instruction.name())?;
        draft.text(" ")?;
        draft.operand_use(0)?;
        for argument in 1..4 {
            draft.text(", ")?;
            draft.operand_use(argument)?;
        }
        let assembly = draft.finish_flags(asm::DUPLICABLE, 0, 0, false, true)?;
        self.builder.asm(assembly, &operands)?;
        Ok(Selected::Object(output))
    }
}
