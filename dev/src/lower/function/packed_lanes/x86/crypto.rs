//! Original AES and carryless multiplication calls keep full XMM storage.
use super::{Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::{lowir::asm, support::llvm_symbols::PackedCrypto};

impl Lower<'_, '_, '_> {
    pub(super) fn packed_crypto(
        &mut self,
        operation: PackedCrypto,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        use PackedCrypto::{
            CarrylessMultiply, Decrypt, DecryptLast, Encrypt, EncryptLast, InverseMix, KeyAssist,
        };
        let (parameters, inputs, immediate) = if matches!(operation, KeyAssist | CarrylessMultiply)
        {
            let (Some((&ty, parameters)), Some((&imm, inputs))) =
                (parameters.split_last(), inputs.split_last())
            else {
                return Err("LLVM x86 packed cryptography requires its checked immediate");
            };
            if ty != TypeId::primitive(Primitive::U8) {
                return Err("LLVM x86 packed cryptography requires a byte immediate");
            }
            let immediate = self
                .x86_immediate_byte(imm)?
                .ok_or("LLVM x86 packed cryptography requires a constant immediate")?;
            (parameters, inputs, Some(immediate))
        } else {
            (parameters, inputs, None)
        };
        let shape = SimdShape::Ready {
            lane: TypeId::primitive(Primitive::I64),
            count: 2,
        };
        if parameters.len() != inputs.len()
            || parameters.iter().any(|&ty| ty != result)
            || self
                .context
                .aggregates
                .simd_shape(self.context.types, result)?
                != shape
        {
            return Err("LLVM x86 packed cryptography differs from its actual signature");
        }
        let (left, right) = match (operation, inputs) {
            (InverseMix | KeyAssist, &[left]) => (left, None),
            (Encrypt | EncryptLast | Decrypt | DecryptLast | CarrylessMultiply, &[left, right]) => {
                (left, Some(right))
            }
            _ => return Err("LLVM x86 packed cryptography changed its actual vector arity"),
        };
        let instruction = match operation {
            Encrypt => "aesenc",
            EncryptLast => "aesenclast",
            Decrypt => "aesdec",
            DecryptLast => "aesdeclast",
            InverseMix => "aesimc",
            KeyAssist => "aeskeygenassist",
            CarrylessMultiply => "pclmulqdq",
        };
        self.crypto_xmm(left, right, result, instruction, immediate)
    }

    fn crypto_xmm(
        &mut self,
        left: ir::ValueId,
        right: Option<ir::ValueId>,
        result: TypeId,
        instruction: &str,
        immediate: Option<u8>,
    ) -> Result<Selected, &'static str> {
        let left = self.vector_address(left)?;
        let right = right.map(|id| self.vector_address(id)).transpose()?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM x86 packed operation lost its output storage")?;
        let left = self.pointer(left)?;
        let output_pointer = self.pointer(output)?;
        let mut draft = self.context.output.assembly()?;
        draft.binding(
            asm::Kind::Vector,
            None,
            right.is_some(),
            true,
            right.is_none(),
        )?;
        draft.operand(asm::Kind::Vector)?;
        draft.text(instruction)?;
        draft.text(" ")?;
        draft.operand_use(0)?;
        draft.text(", ")?;
        draft.operand_use(1)?;
        if let Some(immediate) = immediate {
            draft.text(&format!(", {immediate}"))?;
        }
        let assembly = draft.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::None)?;
        if let Some(right) = right {
            let right = self.pointer(right)?;
            self.builder.asm(assembly, &[left, output_pointer, right])?;
        } else {
            self.builder.asm(assembly, &[output_pointer, left])?;
        }
        Ok(Selected::Object(output))
    }
}
