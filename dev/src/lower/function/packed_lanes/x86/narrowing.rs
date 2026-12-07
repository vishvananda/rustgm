//! Masked integer narrowing retains the source width and destination write mask.
use super::{Convert, Kind, Lower, Primitive, Selected, SimdShape, Type, TypeId, ir};
use crate::{
    lowir::asm::{self, FixedRegister, Memory, Output, Registers},
    support::llvm_symbols::{MaskedNarrowing, Narrowing, NarrowingLanes, VectorWidth},
};

impl Lower<'_, '_, '_> {
    pub(super) fn masked_narrowing(
        &mut self,
        operation: MaskedNarrowing,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[first, second, mask], &[first_value, second_value, selection]) =
            (parameters, inputs)
        else {
            return Err("LLVM x86 narrowing requires three checked inputs");
        };
        let (source_type, source, destination_type, destination) = if operation.store {
            (second, second_value, first, first_value)
        } else {
            (first, first_value, second, second_value)
        };
        let (source_register, width) = super::vector_register(operation.width);
        let (source_bits, destination_bits, opcode) = lane_encoding(operation.lanes);
        let count = width / source_bits;
        let destination_width = (count * destination_bits).max(128);
        let (mask_ty, mask_register) = match count {
            2..=8 => (Primitive::U8, Type::U16),
            16 => (Primitive::U16, Type::U16),
            32 => (Primitive::U32, Type::U32),
            _ => return Err("invalid x86 narrowing lane count"),
        };
        let types = self.context.types;
        let aggregates = self.context.aggregates;
        // The signed declarations for saturating stores retain the same source bits.
        let unsigned = operation.kind == Narrowing::UnsignedSaturate && !operation.store;
        let packed_source = SimdShape::Ready {
            lane: integer(source_bits, unsigned),
            count,
        };
        let valid_destination = if operation.store {
            result == TypeId::UNIT
                && types.kind(destination_type)
                    == Some(Kind::Pointer {
                        mutable: true,
                        pointee: TypeId::primitive(Primitive::I8),
                    })
        } else {
            result == destination_type
                && aggregates.simd_shape(types, result)?
                    == (SimdShape::Ready {
                        lane: integer(destination_bits, unsigned),
                        count: destination_width / destination_bits,
                    })
        };
        if !valid_destination
            || mask != TypeId::primitive(mask_ty)
            || aggregates.simd_shape(types, source_type)? != packed_source
        {
            return Err("LLVM x86 narrowing differs from its actual signature");
        }
        let mask = self.value(selection)?.runtime()?;
        let mask = if mask_ty == Primitive::U8 {
            self.builder.convert(Convert::Zext, mask_register, mask)?
        } else {
            mask
        };
        let destination_register = if destination_width == 128 {
            asm::Kind::Vector
        } else {
            asm::Kind::WideVector(asm::Wide::Ymm)
        };
        let assembly = encode(
            self.context.output.assembly()?,
            operation,
            opcode,
            source_register,
            destination_register,
            mask_register,
        )?;
        let source = self.vector_address(source)?;
        let source = self.pointer(source)?;
        if operation.store {
            let destination = self.value(destination)?.runtime()?;
            self.builder.asm(assembly, &[mask, source, destination])?;
            return Ok(Selected::Unit);
        }
        let merge = self.vector_address(destination)?;
        let merge = self.pointer(merge)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM x86 narrowing lost its result storage")?;
        let result = self.pointer(output)?;
        self.builder.asm(assembly, &[mask, source, merge, result])?;
        Ok(Selected::Object(output))
    }
}

const fn lane_encoding(lanes: NarrowingLanes) -> (u64, u64, u8) {
    match lanes {
        NarrowingLanes::WordByte => (16, 8, 0),
        NarrowingLanes::DoublewordByte => (32, 8, 1),
        NarrowingLanes::QuadwordByte => (64, 8, 2),
        NarrowingLanes::DoublewordWord => (32, 16, 3),
        NarrowingLanes::QuadwordWord => (64, 16, 4),
        NarrowingLanes::QuadwordDoubleword => (64, 32, 5),
    }
}

const fn integer(bits: u64, unsigned: bool) -> TypeId {
    TypeId::primitive(match (bits, unsigned) {
        (8, false) => Primitive::I8,
        (8, true) => Primitive::U8,
        (16, false) => Primitive::I16,
        (16, true) => Primitive::U16,
        (32, false) => Primitive::I32,
        (32, true) => Primitive::U32,
        (_, false) => Primitive::I64,
        (_, true) => Primitive::U64,
    })
}

fn encode(
    mut draft: asm::Draft<'_>,
    operation: MaskedNarrowing,
    lane_opcode: u8,
    source: asm::Kind,
    destination: asm::Kind,
    mask: Type,
) -> Result<asm::AssemblyId, &'static str> {
    draft.bind(
        asm::Kind::Mask(mask),
        Registers::Fixed(FixedRegister::Mask(1)),
        true,
        Output::None,
        false,
    )?;
    draft.bind(
        source,
        Registers::Fixed(FixedRegister::Vector(1)),
        true,
        Output::None,
        false,
    )?;
    let (mod_rm, memory, flags) = if operation.store {
        draft.binding(asm::Kind::Pointer, Some(asm::Gpr::Ax), true, false, false)?;
        (0x08, Memory::ReadWrite, asm::SIDE_EFFECT)
    } else {
        draft.bind(
            destination,
            Registers::Fixed(FixedRegister::Vector(0)),
            true,
            Output::Snapshot,
            false,
        )?;
        (0xc8, Memory::None, asm::DUPLICABLE)
    };
    let opcode = lane_opcode
        + match operation.kind {
            Narrowing::Truncate => 0x30,
            Narrowing::SignedSaturate => 0x20,
            Narrowing::UnsignedSaturate => 0x10,
        };
    let length = match operation.width {
        VectorWidth::Xmm => 0x09,
        VectorWidth::Ymm => 0x29,
        VectorWidth::Zmm => 0x49,
    };
    // EVEX.F3.0F38.W0. ModRM.reg is the wide source and ModRM.r/m the destination.
    draft.text(&format!(
        ".byte 0x62, 0xf2, 0x7e, {length:#04x}, {opcode:#04x}, {mod_rm:#04x}"
    ))?;
    draft.finish_memory(flags, 0, 0, false, memory)
}
