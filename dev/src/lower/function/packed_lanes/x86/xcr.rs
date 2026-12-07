//! XGETBV reads the selected extended control register through EDX:EAX.
use super::{Lower, Primitive, Selected, Type, TypeId, ir, processor::combine_register_words};
use crate::lowir::asm;

impl Lower<'_, '_, '_> {
    pub(super) fn read_xcr(
        &mut self,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let word = TypeId::primitive(Primitive::U32);
        let &[index] = inputs else {
            return Err("LLVM XGETBV requires one checked control-register index");
        };
        if parameters != [word] || result != TypeId::primitive(Primitive::I64) {
            return Err("LLVM XGETBV differs from its actual signature");
        }
        let low = self
            .allocate(word)?
            .ok_or("LLVM XGETBV lost its low word")?;
        let high = self
            .allocate(word)?
            .ok_or("LLVM XGETBV lost its high word")?;
        let arguments = [
            self.value(index)?.runtime()?,
            self.pointer(low)?,
            self.pointer(high)?,
        ];
        let mut assembly = self.context.output.assembly()?;
        let integer = asm::Kind::Integer(Type::U32);
        assembly.binding(integer, Some(asm::Gpr::Cx), true, false, false)?;
        assembly.binding(integer, Some(asm::Gpr::Ax), false, true, true)?;
        assembly.binding(integer, Some(asm::Gpr::Dx), false, true, true)?;
        assembly.text(".byte 0x0f, 0x01, 0xd0")?;
        let assembly = assembly.finish_memory(asm::SIDE_EFFECT, 0, 0, false, asm::Memory::None)?;
        self.builder.asm(assembly, &arguments)?;
        combine_register_words(&mut self.builder, low, high).map(Selected::Runtime)
    }
}
