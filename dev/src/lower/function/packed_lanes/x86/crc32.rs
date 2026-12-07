//! SSE4.2 CRC32C updates the low 32-bit polynomial remainder.
use super::{Lower, Primitive, Selected, Type, TypeId, ir};
use crate::{lowir::asm, support::llvm_symbols::InputWidth};

impl Lower<'_, '_, '_> {
    pub(super) fn crc32(
        &mut self,
        width: InputWidth,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[remainder, data], &[initial, input]) = (parameters, inputs) else {
            return Err("LLVM CRC32C requires a checked remainder and input");
        };
        let (primitive, operand, encoding) = match width {
            InputWidth::Byte => (
                Primitive::U8,
                Type::U8,
                ".byte 0xf2, 0x0f, 0x38, 0xf0, 0xc1",
            ),
            InputWidth::Word => (
                Primitive::U16,
                Type::U16,
                ".byte 0x66, 0xf2, 0x0f, 0x38, 0xf1, 0xc1",
            ),
            InputWidth::Doubleword => (
                Primitive::U32,
                Type::U32,
                ".byte 0xf2, 0x0f, 0x38, 0xf1, 0xc1",
            ),
            InputWidth::Quadword => (
                Primitive::U64,
                Type::I64,
                ".byte 0xf2, 0x48, 0x0f, 0x38, 0xf1, 0xc1",
            ),
        };
        let (remainder_type, storage) = if width == InputWidth::Quadword {
            (Primitive::U64, Type::I64)
        } else {
            (Primitive::U32, Type::U32)
        };
        if remainder != TypeId::primitive(remainder_type)
            || result != remainder
            || data != TypeId::primitive(primitive)
        {
            return Err("LLVM CRC32C differs from its actual signature");
        }
        let output = self
            .allocate(result)?
            .ok_or("LLVM CRC32C lost its output storage")?;
        let arguments = [
            self.value(initial)?.runtime()?,
            self.pointer(output)?,
            self.value(input)?.runtime()?,
        ];
        let mut assembly = self.context.output.assembly()?;
        assembly.binding(
            asm::Kind::Integer(storage),
            Some(asm::Gpr::Ax),
            true,
            true,
            true,
        )?;
        assembly.binding(
            asm::Kind::Integer(operand),
            Some(asm::Gpr::Cx),
            true,
            false,
            false,
        )?;
        // CPPGM 0.13.4 lacks the mnemonic. ModRM C1 updates EAX or RAX from CX's selected view.
        assembly.text(encoding)?;
        self.builder.asm(
            assembly.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::None)?,
            &arguments,
        )?;
        self.builder
            .load(storage, output.operand)
            .map(Selected::Runtime)
    }
}
