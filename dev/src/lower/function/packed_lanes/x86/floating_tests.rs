//! AVX tests select status bits from the sign bits of the authored vector lanes.
use super::{FloatingLanes, Lower, Primitive, Selected, Type, TypeId, ir};
use crate::{
    lowir::{asm, vocabulary::Convert},
    support::llvm_symbols::FloatingTest,
};

impl Lower<'_, '_, '_> {
    pub(super) fn floating_test_call(
        &mut self,
        lanes: FloatingLanes,
        condition: FloatingTest,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[left_ty, right_ty], &[left, right]) = (parameters, inputs) else {
            return Err("LLVM AVX floating test requires two checked vectors");
        };
        if left_ty != right_ty
            || result != TypeId::primitive(Primitive::I32)
            || !self.matches_floating_lanes(lanes, left_ty)?
        {
            return Err("LLVM AVX floating test differs from its actual signature");
        }
        let registers = if lanes.wide {
            asm::Kind::WideVector(asm::Wide::Ymm)
        } else {
            asm::Kind::Vector
        };
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let output = self
            .allocate(TypeId::primitive(Primitive::U8))?
            .ok_or("LLVM AVX floating test lost its condition byte")?;
        let operands = [
            self.pointer(output)?,
            self.pointer(left)?,
            self.pointer(right)?,
        ];
        let mut draft = self.context.output.assembly()?;
        draft.binding(asm::Kind::Integer(Type::U8), None, false, true, true)?;
        draft.operand(registers)?;
        draft.operand(registers)?;
        draft.text(if lanes.doubles {
            "vtestpd "
        } else {
            "vtestps "
        })?;
        draft.operand_use(1)?;
        draft.text(", ")?;
        draft.operand_use(2)?;
        draft.text("\n")?;
        draft.text(condition.flag_read())?;
        draft.text(" ")?;
        draft.operand_use(0)?;
        let assembly = draft.finish_flags(asm::DUPLICABLE, 0, asm::FLAGS, false, true)?;
        self.builder.asm(assembly, &operands)?;
        let value = self.builder.load(Type::U8, output.operand)?;
        self.builder
            .convert(Convert::Zext, Type::I32, value)
            .map(Selected::Runtime)
    }
}
