//! Processor reads retain their side effects and exact output registers.
use super::{Address, Kind, Lower, Primitive, Selected, Type, TypeId, ir};
use crate::{
    lowir::{
        asm,
        vocabulary::{Binary, Convert},
    },
    support::llvm_symbols::{EntropyWidth, ProcessorRead},
};

impl Lower<'_, '_, '_> {
    pub(super) fn processor_read(
        &mut self,
        operation: ProcessorRead,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        if !parameters.is_empty() || !inputs.is_empty() {
            return Err("LLVM x86 processor read has unexpected inputs");
        }
        match operation {
            ProcessorRead::Entropy { seed, width } => self.entropy(seed, width, result),
            ProcessorRead::Timestamp { auxiliary } => self.timestamp(auxiliary, result),
        }
    }

    fn entropy(
        &mut self,
        seed: bool,
        width: EntropyWidth,
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (primitive, storage, register) = match width {
            EntropyWidth::Word => (Primitive::U16, Type::U16, "ax"),
            EntropyWidth::Doubleword => (Primitive::U32, Type::U32, "eax"),
            EntropyWidth::Quadword => (Primitive::U64, Type::I64, "rax"),
        };
        let (output, word, success) = self.processor_pair(result, [primitive, Primitive::I32])?;
        let arguments = [self.pointer(word)?, self.pointer(success)?];
        let mut draft = self.context.output.assembly()?;
        draft.binding(
            asm::Kind::Integer(storage),
            Some(asm::Gpr::Ax),
            false,
            true,
            true,
        )?;
        draft.binding(
            asm::Kind::Integer(Type::U32),
            Some(asm::Gpr::Dx),
            false,
            true,
            true,
        )?;
        let mnemonic = if seed { "rdseed" } else { "rdrand" };
        draft.text(&format!("{mnemonic} {register}\nsetb dl\nmovzx edx, dl"))?;
        let assembly =
            draft.finish_memory(asm::SIDE_EFFECT, 0, asm::FLAGS, false, asm::Memory::None)?;
        self.builder.asm(assembly, &arguments)?;
        Ok(Selected::Object(output))
    }

    fn timestamp(&mut self, auxiliary: bool, result: TypeId) -> Result<Selected, &'static str> {
        let pair = if auxiliary {
            Some(self.processor_pair(result, [Primitive::U64, Primitive::U32])?)
        } else if result == TypeId::primitive(Primitive::U64) {
            None
        } else {
            return Err("LLVM RDTSC differs from its actual result type");
        };
        let word = TypeId::primitive(Primitive::U32);
        let low = self
            .allocate(word)?
            .ok_or("LLVM timestamp lost its low word")?;
        let high = self
            .allocate(word)?
            .ok_or("LLVM timestamp lost its high word")?;
        let slots = [self.pointer(low)?, self.pointer(high)?];
        let auxiliary = pair.map(|(_, _, aux)| self.pointer(aux)).transpose()?;
        let mut draft = self.context.output.assembly()?;
        let integer = asm::Kind::Integer(Type::U32);
        draft.binding(integer, Some(asm::Gpr::Ax), false, true, true)?;
        draft.binding(integer, Some(asm::Gpr::Dx), false, true, true)?;
        if auxiliary.is_some() {
            draft.binding(integer, Some(asm::Gpr::Cx), false, true, true)?;
            draft.text("rdtscp")?;
        } else {
            draft.text("rdtsc")?;
        }
        let assembly = draft.finish_memory(asm::SIDE_EFFECT, 0, 0, false, asm::Memory::None)?;
        if let Some(auxiliary) = auxiliary {
            self.builder
                .asm(assembly, &[slots[0], slots[1], auxiliary])?;
        } else {
            self.builder.asm(assembly, &slots)?;
        }
        let counter = combine_register_words(&mut self.builder, low, high)?;
        if let Some((output, clock, _)) = pair {
            self.builder.store(counter, clock.operand)?;
            Ok(Selected::Object(output))
        } else {
            Ok(Selected::Runtime(counter))
        }
    }

    fn processor_pair(
        &mut self,
        result: TypeId,
        fields: [Primitive; 2],
    ) -> Result<(Address, Address, Address), &'static str> {
        let types = self.context.types;
        let fields = fields.map(TypeId::primitive);
        if !matches!(types.kind(result), Some(Kind::Tuple(actual)) if types.list(actual) == Some(&fields))
        {
            return Err("LLVM x86 processor read differs from its actual tuple type");
        }
        let layout = self.context.layout(result)?;
        let [variant] = self.context.layouts.variants(&layout) else {
            return Err("LLVM x86 processor read needs its actual tuple layout");
        };
        let &[first, second] = self.context.layouts.offsets(variant) else {
            return Err("LLVM x86 processor read requires its two actual tuple fields");
        };
        let output = self
            .allocate(result)?
            .ok_or("LLVM x86 processor read lost its tuple storage")?;
        Ok((
            output,
            self.offset(output, first)?,
            self.offset(output, second)?,
        ))
    }
}

pub(super) fn combine_register_words(
    builder: &mut crate::lowir::builder::Builder,
    low: Address,
    high: Address,
) -> Result<super::Value, &'static str> {
    let low = builder.load(Type::U32, low.operand)?;
    let high = builder.load(Type::U32, high.operand)?;
    let low = builder.convert(Convert::Zext, Type::I64, low)?;
    let high = builder.convert(Convert::Zext, Type::I64, high)?;
    let shift = builder.integer(Type::I64, 32)?;
    let high = builder.binary(Binary::Shl, high, shift)?;
    builder.binary(Binary::Or, high, low)
}
