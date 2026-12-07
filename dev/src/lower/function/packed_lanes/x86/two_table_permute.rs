//! The selector vector supplies indices into two concatenated source vectors.
use super::{Lower, Primitive, Selected, SimdShape, TypeId, ir, vector_register};
use crate::{
    lowir::asm,
    support::llvm_symbols::{PermuteLane, TwoTablePermute, VectorWidth},
};

enum Encoding {
    Mnemonic(&'static str),
    Fixed { word_bit: bool, opcode: u8 },
}

impl Encoding {
    fn emit(
        self,
        mut draft: asm::Draft<'_>,
        kind: asm::Kind,
        width: VectorWidth,
    ) -> Result<asm::AssemblyId, &'static str> {
        match self {
            Self::Mnemonic(name) => {
                draft.binding(kind, None, true, true, false)?;
                draft.operand(kind)?;
                draft.operand(kind)?;
                draft.text(name)?;
                draft.text(" ")?;
                draft.operand_use(0)?;
                draft.text(", ")?;
                draft.operand_use(1)?;
                draft.text(", ")?;
                draft.operand_use(2)?;
            }
            Self::Fixed { word_bit, opcode } => {
                // CPPGM uses the textual D/Q mnemonics. The other encodings
                // name the tied selectors/result in register 0 and the
                // source tables in registers 1 and 2.
                draft.bind(
                    kind,
                    asm::Registers::Fixed(asm::FixedRegister::Vector(0)),
                    true,
                    asm::Output::Snapshot,
                    false,
                )?;
                for register in [1, 2] {
                    draft.bind(
                        kind,
                        asm::Registers::Fixed(asm::FixedRegister::Vector(register)),
                        true,
                        asm::Output::None,
                        false,
                    )?;
                }
                let evex_w_vvvv = if word_bit { 0xf5 } else { 0x75 };
                let evex_length = match width {
                    VectorWidth::Xmm => 0x08,
                    VectorWidth::Ymm => 0x28,
                    VectorWidth::Zmm => 0x48,
                };
                draft.text(&format!(
                    ".byte 0x62, 0xf2, {evex_w_vvvv:#04x}, {evex_length:#04x}, {opcode:#04x}, 0xc2"
                ))?;
            }
        }
        draft.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::None)
    }
}

impl Lower<'_, '_, '_> {
    pub(super) fn two_table_permute(
        &mut self,
        operation: TwoTablePermute,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[first, selectors, last], &[a, index, b]) = (parameters, inputs) else {
            return Err("LLVM x86 two-table permutation requires three checked vectors");
        };
        let (data, selector, bits, encoding) = lane(operation.lane);
        let (kind, length) = vector_register(operation.width);
        let count = length / bits;
        let shape = |primitive| SimdShape::Ready {
            lane: TypeId::primitive(primitive),
            count,
        };
        let aggregates = self.context.aggregates;
        let types = self.context.types;
        if first != result
            || last != result
            || aggregates.simd_shape(types, result)? != shape(data)
            || aggregates.simd_shape(types, selectors)? != shape(selector)
        {
            return Err("LLVM x86 two-table permutation differs from its actual signature");
        }
        let a = self.vector_address(a)?;
        let index = self.vector_address(index)?;
        let b = self.vector_address(b)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM x86 two-table permutation lost its output storage")?;
        let arguments = [
            self.pointer(index)?,
            self.pointer(output)?,
            self.pointer(a)?,
            self.pointer(b)?,
        ];
        let assembly = encoding.emit(self.context.output.assembly()?, kind, operation.width)?;
        self.builder.asm(assembly, &arguments)?;
        Ok(Selected::Object(output))
    }
}

const fn lane(lane: PermuteLane) -> (Primitive, Primitive, u64, Encoding) {
    use Primitive::{F32, F64, I8, I16, I32, I64};

    let (data, selector, bits, opcode) = match lane {
        PermuteLane::Byte => (I8, I8, 8, 0x75),
        PermuteLane::Word => (I16, I16, 16, 0x75),
        PermuteLane::Doubleword => return (I32, I32, 32, Encoding::Mnemonic("vpermi2d")),
        PermuteLane::Quadword => return (I64, I64, 64, Encoding::Mnemonic("vpermi2q")),
        PermuteLane::Single => (F32, I32, 32, 0x77),
        PermuteLane::Double => (F64, I64, 64, 0x77),
    };
    (
        data,
        selector,
        bits,
        Encoding::Fixed {
            word_bit: matches!(lane, PermuteLane::Word | PermuteLane::Double),
            opcode,
        },
    )
}
