//! Ternary logic consumes three vectors and an immediate truth table.
use super::{Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::{lowir::asm, support::llvm_symbols::VectorWidth};

impl Lower<'_, '_, '_> {
    pub(super) fn ternary_logic(
        &mut self,
        quadword: bool,
        width: VectorWidth,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let &[first, second, third, table] = inputs else {
            return Err("LLVM x86 ternary logic requires three vectors and an immediate");
        };
        let (kind, bits) = match width {
            VectorWidth::Xmm => (asm::Kind::Vector, 128),
            VectorWidth::Ymm => (asm::Kind::WideVector(asm::Wide::Ymm), 256),
            VectorWidth::Zmm => (asm::Kind::WideVector(asm::Wide::Zmm), 512),
        };
        let (lane, lane_bits, instruction) = if quadword {
            (Primitive::I64, 64, "vpternlogq")
        } else {
            (Primitive::I32, 32, "vpternlogd")
        };
        let shape = SimdShape::Ready {
            lane: TypeId::primitive(lane),
            count: bits / lane_bits,
        };
        if parameters != [result, result, result, TypeId::primitive(Primitive::I32)]
            || self
                .context
                .aggregates
                .simd_shape(self.context.types, result)?
                != shape
        {
            return Err("LLVM x86 ternary logic differs from its actual signature");
        }
        let table = self
            .x86_immediate_byte(table)?
            .ok_or("LLVM x86 ternary logic requires an immediate truth table")?;
        let first = self.vector_address(first)?;
        let second = self.vector_address(second)?;
        let third = self.vector_address(third)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM x86 ternary logic lost its output storage")?;
        let arguments = [
            self.pointer(first)?,
            self.pointer(output)?,
            self.pointer(second)?,
            self.pointer(third)?,
        ];
        let mut draft = self.context.output.assembly()?;
        draft.binding(kind, None, true, true, false)?;
        draft.operand(kind)?;
        draft.operand(kind)?;
        draft.text(instruction)?;
        draft.text(" ")?;
        for index in 0..3 {
            draft.operand_use(index)?;
            draft.text(", ")?;
        }
        draft.text(&table.to_string())?;
        let assembly = draft.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::None)?;
        self.builder.asm(assembly, &arguments)?;
        Ok(Selected::Object(output))
    }
}
