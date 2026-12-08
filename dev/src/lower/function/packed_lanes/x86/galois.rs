//! GFNI uses actual byte vectors and affine control bytes at each width.
use super::{Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::{
    lowir::asm,
    support::llvm_symbols::{Galois, VectorWidth},
};

impl Lower<'_, '_, '_> {
    pub(super) fn galois(
        &mut self,
        (operation, width): (Galois, VectorWidth),
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (count, kind) = match width {
            VectorWidth::Xmm => (16, asm::Kind::Vector),
            VectorWidth::Ymm => (32, asm::Kind::WideVector(asm::Wide::Ymm)),
            VectorWidth::Zmm => (64, asm::Kind::WideVector(asm::Wide::Zmm)),
        };
        let (op, immediate, left, right) =
            self.galois_arguments(operation, parameters, inputs, result)?;
        let shape = SimdShape::Ready {
            lane: TypeId::primitive(Primitive::I8),
            count,
        };
        if self
            .context
            .aggregates
            .simd_shape(self.context.types, result)?
            != shape
        {
            return Err("LLVM GFNI requires its actual signed-byte vector width");
        }
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM GFNI lost output storage")?;
        let (left, right, target) = (
            self.pointer(left)?,
            self.pointer(right)?,
            self.pointer(output)?,
        );
        let mut draft = self.context.output.assembly()?;
        let operands = galois_encoding(&mut draft, width, kind, op, immediate)?;
        let assembly = draft.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::None)?;
        // Destructive legacy XMM carries the first input in its output
        // register. AVX/AVX-512 have a separate first source.
        let pointers = if operands {
            [left, target, right]
        } else {
            [target, left, right]
        };
        self.builder.asm(assembly, &pointers)?;
        Ok(Selected::Object(output))
    }

    fn galois_arguments(
        &mut self,
        operation: Galois,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<(u8, Option<u8>, ir::ValueId, ir::ValueId), &'static str> {
        match (operation, parameters, inputs) {
            (Galois::Multiply, &[a, b], &[left, right]) if a == result && b == result => {
                Ok((0xcf, None, left, right))
            }
            (Galois::Affine | Galois::InverseAffine, &[a, b, control], &[left, right, imm])
                if a == result && b == result && control == TypeId::primitive(Primitive::U8) =>
            {
                let immediate = self
                    .x86_immediate_byte(imm)?
                    .ok_or("LLVM GFNI requires a constant control byte")?;
                let opcode = if operation == Galois::Affine {
                    0xce
                } else {
                    0xcf
                };
                Ok((opcode, Some(immediate), left, right))
            }
            _ => Err("LLVM GFNI requires two matching vectors and the selected immediate"),
        }
    }
}

fn galois_encoding(
    draft: &mut asm::Draft<'_>,
    width: VectorWidth,
    kind: asm::Kind,
    opcode: u8,
    immediate: Option<u8>,
) -> Result<bool, &'static str> {
    let legacy = width == VectorWidth::Xmm;
    for number in 0..if legacy { 2 } else { 3 } {
        draft.bind(
            kind,
            asm::Registers::Fixed(asm::FixedRegister::Vector(number)),
            number != 0 || legacy,
            if number == 0 {
                asm::Output::Snapshot
            } else {
                asm::Output::None
            },
            number == 0 && !legacy,
        )?;
    }
    // CPPGM does not have GFNI mnemonics. All register numbers are
    // fixed in the typed bindings above, including the legacy inout.
    let (prefix, modrm) = match (width, immediate.is_some()) {
        (VectorWidth::Xmm, false) => ("0x66, 0x0f, 0x38", 0xc1),
        (VectorWidth::Xmm, true) => ("0x66, 0x0f, 0x3a", 0xc1),
        (VectorWidth::Ymm, false) => ("0xc4, 0xe2, 0x75", 0xc2),
        (VectorWidth::Ymm, true) => ("0xc4, 0xe3, 0xf5", 0xc2),
        (VectorWidth::Zmm, false) => ("0x62, 0xf2, 0x75, 0x48", 0xc2),
        (VectorWidth::Zmm, true) => ("0x62, 0xf3, 0xf5, 0x48", 0xc2),
    };
    draft.text(&format!(".byte {prefix}, {opcode:#04x}, {modrm:#04x}"))?;
    if let Some(immediate) = immediate {
        draft.text(&format!(", {immediate:#04x}"))?;
    }
    Ok(legacy)
}
