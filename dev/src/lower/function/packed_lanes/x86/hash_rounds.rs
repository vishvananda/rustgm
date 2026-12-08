//! Direct SHA-1 and SHA-256 declarations are fixed-width and target-specific.
use super::{Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::{lowir::asm, support::llvm_symbols::HashRounds};

impl Lower<'_, '_, '_> {
    pub(super) fn hash_rounds(
        &mut self,
        operation: HashRounds,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        use HashRounds::{Sha1Rounds4, Sha256Rounds2};
        let shape = SimdShape::Ready {
            lane: TypeId::primitive(Primitive::I32),
            count: 4,
        };
        if self
            .context
            .aggregates
            .simd_shape(self.context.types, result)?
            != shape
        {
            return Err("LLVM SHA requires its actual signed-doubleword XMM vectors");
        }
        let (vectors, inputs, immediate) = if operation == Sha1Rounds4 {
            let (Some((&ty, vectors)), Some((&immediate, inputs))) =
                (parameters.split_last(), inputs.split_last())
            else {
                return Err("LLVM SHA1RNDS4 requires a checked immediate");
            };
            if ty != TypeId::primitive(Primitive::I8) {
                return Err("LLVM SHA1RNDS4 requires a signed-byte immediate");
            }
            let immediate = self
                .x86_immediate_byte(immediate)?
                .ok_or("LLVM SHA1RNDS4 requires a constant control byte")?;
            (vectors, inputs, Some(immediate))
        } else {
            (parameters, inputs, None)
        };
        if vectors.len() != inputs.len() || vectors.iter().any(|&ty| ty != result) {
            return Err("LLVM SHA vector input types differ from the checked output");
        }
        if operation == Sha256Rounds2 {
            let &[left, right, key] = inputs else {
                return Err("LLVM SHA256RNDS2 requires three vectors");
            };
            return self.sha256_pair([left, right, key], result);
        }
        let &[left, right] = inputs else {
            return Err("LLVM SHA message and SHA1 rounds require two vectors");
        };
        let mnemonic = match operation {
            HashRounds::Sha1Message1 => "sha1msg1",
            HashRounds::Sha1Message2 => "sha1msg2",
            HashRounds::Sha1NextE => "sha1nexte",
            Sha1Rounds4 => "sha1rnds4",
            HashRounds::Sha256Message1 => "sha256msg1",
            HashRounds::Sha256Message2 => "sha256msg2",
            Sha256Rounds2 => return Err("LLVM SHA256 rounds require their implicit operand"),
        };
        self.crypto_xmm(left, Some(right), result, mnemonic, immediate)
    }

    fn sha256_pair(
        &mut self,
        [left, right, key]: [ir::ValueId; 3],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let key = self.vector_address(key)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM SHA256 rounds lost output storage")?;
        let args = [
            self.pointer(left)?,
            self.pointer(output)?,
            self.pointer(right)?,
            self.pointer(key)?,
        ];
        let mut draft = self.context.output.assembly()?;
        // XMM0 contains the message plus round constants; it must not
        // alias the destructive state operand or the second source.
        for (number, output) in [(1, true), (2, false), (0, false)] {
            draft.bind(
                asm::Kind::Vector,
                asm::Registers::Fixed(asm::FixedRegister::Vector(number)),
                true,
                if output {
                    asm::Output::Snapshot
                } else {
                    asm::Output::None
                },
                false,
            )?;
        }
        draft.text("sha256rnds2 xmm1, xmm2")?;
        let assembly = draft.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::None)?;
        self.builder.asm(assembly, &args)?;
        Ok(Selected::Object(output))
    }
}
