//! AVX-512 compaction preserves the mask, merging lanes and exact memory footprint.
use super::{Convert, Kind, Lower, Primitive, Selected, SimdShape, Type, TypeId, ir};
use crate::{
    lowir::asm::{self, FixedRegister, Memory, Output, Registers},
    support::llvm_symbols::{Compaction, MaskedCompaction, PackedLane, VectorWidth},
};

impl Lower<'_, '_, '_> {
    pub(super) fn masked_compaction(
        &mut self,
        operation: MaskedCompaction,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[first, second, mask], &[source, merge, selection]) = (parameters, inputs) else {
            return Err("LLVM x86 compaction requires three checked inputs");
        };
        let (vector, width) = super::vector_register(operation.width);
        let (lane, bits) = super::packed_lane(operation.lane);
        let lane = TypeId::primitive(lane);
        let count = width / bits;
        let (mask_ty, mask_register) = match count {
            2..=8 => (Primitive::U8, Type::U16),
            16 => (Primitive::U16, Type::U16),
            32 => (Primitive::U32, Type::U32),
            64 => (Primitive::U64, Type::I64),
            _ => return Err("invalid x86 compaction lane count"),
        };
        let types = self.context.types;
        let aggregates = self.context.aggregates;
        let packed = SimdShape::Ready { lane, count };
        let valid = match operation.kind {
            Compaction::CompressStore => {
                result == TypeId::UNIT
                    && types.kind(first)
                        == Some(Kind::Pointer {
                            mutable: true,
                            pointee: TypeId::primitive(Primitive::I8),
                        })
            }
            Compaction::ExpandLoad => {
                result == second
                    && types.kind(first)
                        == Some(Kind::Pointer {
                            mutable: false,
                            pointee: lane,
                        })
            }
            Compaction::Compress | Compaction::Expand => first == result && second == result,
        };
        if !valid
            || mask != TypeId::primitive(mask_ty)
            || aggregates.simd_shape(types, second)? != packed
        {
            return Err("LLVM x86 compaction differs from its actual signature");
        }
        let mask = self.value(selection)?.runtime()?;
        let mask = if mask_ty == Primitive::U8 {
            self.builder.convert(Convert::Zext, mask_register, mask)?
        } else {
            mask
        };
        let assembly = encode(
            self.context.output.assembly()?,
            operation,
            vector,
            mask_register,
        )?;
        let merge = self.vector_address(merge)?;
        let merge = self.pointer(merge)?;
        if operation.kind == Compaction::CompressStore {
            let destination = self.value(source)?.runtime()?;
            self.builder.asm(assembly, &[mask, merge, destination])?;
            return Ok(Selected::Unit);
        }
        let source = if operation.kind == Compaction::ExpandLoad {
            self.value(source)?.runtime()?
        } else {
            let address = self.vector_address(source)?;
            self.pointer(address)?
        };
        let output = self
            .allocate(result)?
            .ok_or("LLVM x86 compaction lost its result storage")?;
        let result = self.pointer(output)?;
        self.builder.asm(assembly, &[mask, merge, result, source])?;
        Ok(Selected::Object(output))
    }
}

fn encode(
    mut draft: asm::Draft<'_>,
    operation: MaskedCompaction,
    vector: asm::Kind,
    mask: Type,
) -> Result<asm::AssemblyId, &'static str> {
    draft.bind(
        asm::Kind::Mask(mask),
        Registers::Fixed(FixedRegister::Mask(1)),
        true,
        Output::None,
        false,
    )?;
    let (mod_rm, memory, flags, output) = match operation.kind {
        Compaction::Compress => (0xc8, Memory::None, asm::DUPLICABLE, Output::Snapshot),
        Compaction::Expand => (0xc1, Memory::None, asm::DUPLICABLE, Output::Snapshot),
        Compaction::CompressStore => (0x00, Memory::ReadWrite, asm::SIDE_EFFECT, Output::None),
        Compaction::ExpandLoad => (0x00, Memory::ReadOnly, asm::DUPLICABLE, Output::Snapshot),
    };
    draft.bind(
        vector,
        Registers::Fixed(FixedRegister::Vector(0)),
        true,
        output,
        false,
    )?;
    if memory == Memory::None {
        draft.bind(
            vector,
            Registers::Fixed(FixedRegister::Vector(1)),
            true,
            Output::None,
            false,
        )?;
    } else {
        draft.binding(asm::Kind::Pointer, Some(asm::Gpr::Ax), true, false, false)?;
    }
    // CPPGM 0.13.4 lacks these mnemonics. The instructions use EVEX.66.0F38,
    // K1 merging, vector registers 0 and 1, and RAX for memory operands.
    let (expand, w) = match operation.lane {
        PackedLane::Byte => (0x62, 0x7d),
        PackedLane::Word => (0x62, 0xfd),
        PackedLane::Doubleword => (0x89, 0x7d),
        PackedLane::Quadword => (0x89, 0xfd),
        PackedLane::Single => (0x88, 0x7d),
        PackedLane::Double => (0x88, 0xfd),
    };
    let opcode = match operation.kind {
        Compaction::Expand | Compaction::ExpandLoad => expand,
        Compaction::Compress | Compaction::CompressStore => {
            expand
                + if matches!(operation.lane, PackedLane::Byte | PackedLane::Word) {
                    1
                } else {
                    2
                }
        }
    };
    let length = match operation.width {
        VectorWidth::Xmm => 0x09,
        VectorWidth::Ymm => 0x29,
        VectorWidth::Zmm => 0x49,
    };
    draft.text(&format!(
        ".byte 0x62, 0xf2, {w:#04x}, {length:#04x}, {opcode:#04x}, {mod_rm:#04x}"
    ))?;
    draft.finish_memory(flags, 0, 0, false, memory)
}
