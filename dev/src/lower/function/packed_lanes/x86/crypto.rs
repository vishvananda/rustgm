//! Original AES and carryless multiplication calls keep their full vector storage.
use super::{Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::{
    lowir::asm,
    support::llvm_symbols::{AesRound, PackedCrypto, VectorWidth},
};

enum WideEncoding {
    Carryless(u8),
    Aes(AesRound),
}

impl WideEncoding {
    fn emit(self, draft: &mut asm::Draft<'_>, wide: asm::Wide) -> Result<(), &'static str> {
        let kind = asm::Kind::WideVector(wide);
        match self {
            Self::Carryless(immediate) => {
                draft.binding(kind, None, false, true, true)?;
                draft.operand(kind)?;
                draft.operand(kind)?;
                draft.text("vpclmulqdq ")?;
                for index in 0..3 {
                    draft.operand_use(index)?;
                    draft.text(", ")?;
                }
                draft.text(&immediate.to_string())
            }
            Self::Aes(round) => {
                // The pinned assembler has no VAES mnemonics. The bytes name
                // vector registers 0, 1 and 2 in that operand order.
                for (number, output) in [(0, true), (1, false), (2, false)] {
                    draft.bind(
                        kind,
                        asm::Registers::Fixed(asm::FixedRegister::Vector(number)),
                        !output,
                        if output {
                            asm::Output::Snapshot
                        } else {
                            asm::Output::None
                        },
                        output,
                    )?;
                }
                let (_, opcode) = aes_round(round);
                let prefix = match wide {
                    asm::Wide::Ymm => "0xc4, 0xe2, 0x75",
                    asm::Wide::Zmm => "0x62, 0xf2, 0x75, 0x48",
                };
                draft.text(&format!(".byte {prefix}, {opcode:#04x}, 0xc2"))
            }
        }
    }
}

const fn aes_round(round: AesRound) -> (&'static str, u8) {
    match round {
        AesRound::Encrypt => ("aesenc", 0xdc),
        AesRound::EncryptLast => ("aesenclast", 0xdd),
        AesRound::Decrypt => ("aesdec", 0xde),
        AesRound::DecryptLast => ("aesdeclast", 0xdf),
    }
}

impl Lower<'_, '_, '_> {
    pub(super) fn packed_crypto(
        &mut self,
        operation: PackedCrypto,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        use PackedCrypto::{CarrylessMultiply, InverseMix, KeyAssist, Round};

        let (parameters, inputs, immediate) =
            if matches!(operation, KeyAssist | CarrylessMultiply(_)) {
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
        let wide = match operation {
            Round(_, VectorWidth::Ymm) | CarrylessMultiply(VectorWidth::Ymm) => {
                Some(asm::Wide::Ymm)
            }
            Round(_, VectorWidth::Zmm) | CarrylessMultiply(VectorWidth::Zmm) => {
                Some(asm::Wide::Zmm)
            }
            _ => None,
        };
        let shape = SimdShape::Ready {
            lane: TypeId::primitive(Primitive::I64),
            count: match wide {
                Some(asm::Wide::Ymm) => 4,
                Some(asm::Wide::Zmm) => 8,
                None => 2,
            },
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
        if let Some(wide) = wide {
            let &[left, right] = inputs else {
                return Err("LLVM x86 wide cryptography requires its two vectors");
            };
            let encoding = match (operation, immediate) {
                (Round(round, _), None) => WideEncoding::Aes(round),
                (CarrylessMultiply(_), Some(immediate)) => WideEncoding::Carryless(immediate),
                _ => return Err("LLVM x86 wide cryptography has a mismatched operation"),
            };
            return self.crypto_wide([left, right], result, wide, encoding);
        }
        let (left, right) = match (operation, inputs) {
            (InverseMix | KeyAssist, &[left]) => (left, None),
            (Round(..) | CarrylessMultiply(_), &[left, right]) => (left, Some(right)),
            _ => return Err("LLVM x86 packed cryptography changed its actual vector arity"),
        };
        let instruction = match operation {
            Round(round, _) => aes_round(round).0,
            InverseMix => "aesimc",
            KeyAssist => "aeskeygenassist",
            CarrylessMultiply(_) => "pclmulqdq",
        };
        self.crypto_xmm(left, right, result, instruction, immediate)
    }

    fn crypto_wide(
        &mut self,
        [left, right]: [ir::ValueId; 2],
        result: TypeId,
        wide: asm::Wide,
        encoding: WideEncoding,
    ) -> Result<Selected, &'static str> {
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM x86 wide cryptography lost its output storage")?;
        let pointers = [
            self.pointer(output)?,
            self.pointer(left)?,
            self.pointer(right)?,
        ];
        let mut draft = self.context.output.assembly()?;
        encoding.emit(&mut draft, wide)?;
        let assembly = draft.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::None)?;
        self.builder.asm(assembly, &pointers)?;
        Ok(Selected::Object(output))
    }

    pub(super) fn crypto_xmm(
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
