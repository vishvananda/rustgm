//! The original AVX unaligned integer load reads one 32-byte value.
use super::{Kind, Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::lowir::asm;

impl Lower<'_, '_, '_> {
    pub(super) fn avx_unaligned_load(
        &mut self,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[pointer], &[input]) = (parameters, inputs) else {
            return Err("LLVM AVX unaligned load requires one checked pointer");
        };
        let lane = TypeId::primitive(Primitive::I8);
        let types = self.context.types;
        if types.kind(pointer)
            != Some(Kind::Pointer {
                mutable: false,
                pointee: lane,
            })
            || self.context.aggregates.simd_shape(types, result)?
                != (SimdShape::Ready { lane, count: 32 })
        {
            return Err("LLVM AVX unaligned load differs from its actual signature");
        }
        let source = self.value(input)?.runtime()?;
        let destination = self
            .allocate(result)?
            .ok_or("LLVM AVX unaligned load lost its result storage")?;
        let output = self.pointer(destination)?;
        let mut assembly = self.context.output.assembly()?;
        assembly.binding(asm::Kind::Pointer, Some(asm::Gpr::Ax), true, false, false)?;
        assembly.bind(
            asm::Kind::WideVector(asm::Wide::Ymm),
            asm::Registers::Fixed(asm::FixedRegister::Vector(0)),
            false,
            asm::Output::Snapshot,
            true,
        )?;
        // CPPGM 0.13.4 admits byte directives but has no VLDDQU mnemonic.
        // VEX.256.F2.0F F0 /r with ModRM 00 encodes vlddqu ymm0, ymmword ptr [rax].
        assembly.text(".byte 0xc5, 0xff, 0xf0, 0x00")?;
        let assembly =
            assembly.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::ReadOnly)?;
        self.builder.asm(assembly, &[source, output])?;
        Ok(Selected::Object(destination))
    }
}
