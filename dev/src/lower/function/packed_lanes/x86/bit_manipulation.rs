//! Scalar BMI1 and BMI2 instructions use the original input and control words.
use super::{Lower, Primitive, Selected, Type, TypeId, ir};
use crate::{lowir::asm, support::llvm_symbols::BitManipulation};

impl Lower<'_, '_, '_> {
    pub(super) fn bit_manipulation(
        &mut self,
        instruction: BitManipulation,
        wide: bool,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let &[input, control] = inputs else {
            return Err("LLVM x86 bit manipulation requires two checked input words");
        };
        let (primitive, storage) = if wide {
            (Primitive::U64, Type::I64)
        } else {
            (Primitive::U32, Type::U32)
        };
        let word = TypeId::primitive(primitive);
        if parameters != [word, word] || result != word {
            return Err("LLVM x86 bit manipulation differs from its actual signature");
        }
        let output = self
            .allocate(word)?
            .ok_or("LLVM x86 bit manipulation lost its result storage")?;
        let arguments = [
            self.value(input)?.runtime()?,
            self.value(control)?.runtime()?,
            self.pointer(output)?,
        ];
        let mut assembly = self.context.output.assembly()?;
        let integer = asm::Kind::Integer(storage);
        assembly.binding(integer, Some(asm::Gpr::Cx), true, false, false)?;
        assembly.binding(integer, Some(asm::Gpr::Dx), true, false, false)?;
        assembly.binding(integer, Some(asm::Gpr::Ax), false, true, true)?;
        // CPPGM 0.13.4 lacks these mnemonics. The instructions use VEX map 0F38
        // and an AX destination. BEXTR/BZHI encode DX in VEX.vvvv and CX in
        // ModRM.r/m. PDEP/PEXT encode CX in VEX.vvvv and DX in ModRM.r/m.
        let (prefix, opcode, modrm) = match instruction {
            BitManipulation::ExtractRange => (0x68, 0xf7, 0xc1),
            BitManipulation::ZeroHigh => (0x68, 0xf5, 0xc1),
            BitManipulation::Deposit => (0x73, 0xf5, 0xc2),
            BitManipulation::ExtractMasked => (0x72, 0xf5, 0xc2),
        };
        let prefix = prefix | (u8::from(wide) << 7);
        assembly.text(&format!(
            ".byte 0xc4, 0xe2, {prefix:#04x}, {opcode:#04x}, {modrm:#04x}"
        ))?;
        let assembly = assembly.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::None)?;
        self.builder.asm(assembly, &arguments)?;
        self.builder
            .load(storage, output.operand)
            .map(Selected::Runtime)
    }
}
