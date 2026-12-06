//! Native vector memory operations preserve the declared address and access effects.
use super::{Kind, Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::lowir::asm;

impl Lower<'_, '_, '_> {
    pub(super) fn unaligned_integer_load(
        &mut self,
        wide: bool,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[pointer], &[input]) = (parameters, inputs) else {
            return Err("LLVM x86 unaligned integer load requires one checked pointer");
        };
        let lane = TypeId::primitive(Primitive::I8);
        let types = self.context.types;
        let (count, kind, encoding) = if wide {
            // VEX.256.F2.0F F0 /r loads YMM0 from RAX.
            (
                32,
                asm::Kind::WideVector(asm::Wide::Ymm),
                ".byte 0xc5, 0xff, 0xf0, 0x00",
            )
        } else {
            // Legacy F2.0F F0 /r loads XMM0 from RAX.
            (16, asm::Kind::Vector, ".byte 0xf2, 0x0f, 0xf0, 0x00")
        };
        if types.kind(pointer)
            != Some(Kind::Pointer {
                mutable: false,
                pointee: lane,
            })
            || self.context.aggregates.simd_shape(types, result)?
                != (SimdShape::Ready { lane, count })
        {
            return Err("LLVM x86 unaligned integer load differs from its actual signature");
        }
        let source = self.value(input)?.runtime()?;
        let destination = self
            .allocate(result)?
            .ok_or("LLVM x86 unaligned integer load lost its result storage")?;
        let output = self.pointer(destination)?;
        let mut assembly = self.context.output.assembly()?;
        assembly.binding(asm::Kind::Pointer, Some(asm::Gpr::Ax), true, false, false)?;
        assembly.bind(
            kind,
            asm::Registers::Fixed(asm::FixedRegister::Vector(0)),
            false,
            asm::Output::Snapshot,
            true,
        )?;
        // CPPGM 0.13.4 admits byte directives but has no LDDQU or VLDDQU mnemonic.
        assembly.text(encoding)?;
        let assembly =
            assembly.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::ReadOnly)?;
        self.builder.asm(assembly, &[source, output])?;
        Ok(Selected::Object(destination))
    }

    pub(super) fn sse2_masked_store(
        &mut self,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[data, mask, pointer], &[source, selection, destination]) = (parameters, inputs)
        else {
            return Err("LLVM SSE2 masked store requires two checked vectors and a pointer");
        };
        let lane = TypeId::primitive(Primitive::I8);
        let types = self.context.types;
        if result != TypeId::UNIT
            || data != mask
            || self.context.aggregates.simd_shape(types, data)?
                != (SimdShape::Ready { lane, count: 16 })
            || types.kind(pointer)
                != Some(Kind::Pointer {
                    mutable: true,
                    pointee: lane,
                })
        {
            return Err("LLVM SSE2 masked store differs from its actual signature");
        }
        let source = self.vector_address(source)?;
        let selection = self.vector_address(selection)?;
        let arguments = [
            self.pointer(source)?,
            self.pointer(selection)?,
            self.value(destination)?.runtime()?,
        ];
        let mut assembly = self.context.output.assembly()?;
        for index in 0..2 {
            assembly.bind(
                asm::Kind::Vector,
                asm::Registers::Fixed(asm::FixedRegister::Vector(index)),
                true,
                asm::Output::None,
                false,
            )?;
        }
        assembly.binding(asm::Kind::Pointer, Some(asm::Gpr::Di), true, false, false)?;
        // CPPGM 0.13.4 has no MASKMOVDQU mnemonic. The encoding reads XMM0,
        // XMM1 and the implicit RDI address. The mask's high bits select bytes.
        assembly.text(".byte 0x66, 0x0f, 0xf7, 0xc1")?;
        let assembly =
            assembly.finish_memory(asm::SIDE_EFFECT, 0, 0, false, asm::Memory::ReadWrite)?;
        self.builder.asm(assembly, &arguments)?;
        Ok(Selected::Unit)
    }
}
