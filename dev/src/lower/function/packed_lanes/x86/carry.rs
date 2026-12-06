//! Carry and borrow intrinsics return the flag and wrapped word in a real tuple.
use super::{Kind, Lower, Primitive, Selected, Type, TypeId, ir};
use crate::lowir::asm;

impl Lower<'_, '_, '_> {
    pub(super) fn x86_carry(
        &mut self,
        subtract: bool,
        wide: bool,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let &[carry, left, right] = inputs else {
            return Err("LLVM x86 carry arithmetic requires three checked inputs");
        };
        let (word, storage) = if wide {
            (TypeId::primitive(Primitive::U64), Type::I64)
        } else {
            (TypeId::primitive(Primitive::U32), Type::U32)
        };
        let flag = TypeId::primitive(Primitive::U8);
        let types = self.context.types;
        if parameters != [flag, word, word]
            || !matches!(types.kind(result), Some(Kind::Tuple(fields)) if types.list(fields) == Some(&[flag, word]))
        {
            return Err("LLVM x86 carry arithmetic differs from its actual signature");
        }
        let layout = self.context.layout(result)?;
        let [variant] = self.context.layouts.variants(&layout) else {
            return Err("LLVM x86 carry result requires its actual tuple layout");
        };
        let &[flag_offset, word_offset] = self.context.layouts.offsets(variant) else {
            return Err("LLVM x86 carry result requires two actual tuple fields");
        };
        let output = self
            .allocate(result)?
            .ok_or("LLVM x86 carry arithmetic lost its tuple storage")?;
        let flag_destination = self.offset(output, flag_offset)?;
        let word_destination = self.offset(output, word_offset)?;
        let arguments = [
            self.value(carry)?.runtime()?,
            self.pointer(flag_destination)?,
            self.value(left)?.runtime()?,
            self.pointer(word_destination)?,
            self.value(right)?.runtime()?,
        ];
        let assembly = emit(self.context.output.assembly()?, subtract, wide, storage)?;
        self.builder.asm(assembly, &arguments)?;
        Ok(Selected::Object(output))
    }
}

fn emit(
    mut draft: asm::Draft<'_>,
    subtract: bool,
    wide: bool,
    storage: Type,
) -> Result<asm::AssemblyId, &'static str> {
    draft.binding(
        asm::Kind::Integer(Type::U8),
        Some(asm::Gpr::Dx),
        true,
        true,
        true,
    )?;
    let integer = asm::Kind::Integer(storage);
    draft.binding(integer, Some(asm::Gpr::Ax), true, true, true)?;
    draft.binding(integer, Some(asm::Gpr::Cx), true, false, false)?;
    let opcode = if subtract { "sbb" } else { "adc" };
    let operands = if wide { "rax, rcx" } else { "eax, ecx" };
    // Adding 255 sets carry for every nonzero input byte. ADC/SBB consume it,
    // and SETB replaces the original byte with exactly zero or one.
    draft.text(&format!("add dl, 255\n{opcode} {operands}\nsetb dl"))?;
    draft.finish_memory(asm::DUPLICABLE, 0, asm::FLAGS, false, asm::Memory::None)
}
