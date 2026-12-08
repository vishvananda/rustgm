//! AVX-512 indexed operations retain their destructive mask and exact memory effect.
use super::{Convert, Kind, Lower, Primitive, Selected, SimdShape, Type, TypeId, ir};
use crate::{
    lowir::asm::{self, FixedRegister, Memory, Output, Registers},
    sema::target_features,
    support::llvm_symbols::{GatherLane, IndexedMemory, VectorWidth},
};

struct Operands<T> {
    base: T,
    mask: T,
    index: T,
    data: T,
    scale: T,
}

impl<T: Copy> Operands<T> {
    fn from_order(store: bool, values: &[T]) -> Result<Self, &'static str> {
        let &[first, second, index, fourth, scale] = values else {
            return Err("LLVM x86 indexed memory requires five checked inputs");
        };
        let (base, mask, data) = if store {
            (first, second, fourth)
        } else {
            (second, fourth, first)
        };
        Ok(Self {
            base,
            mask,
            index,
            data,
            scale,
        })
    }
}

impl Lower<'_, '_, '_> {
    pub(super) fn indexed_memory(
        &mut self,
        operation: IndexedMemory,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let expected = Operands::from_order(operation.store, parameters)?;
        let input = Operands::from_order(operation.store, inputs)?;
        let shape = operation.shape;
        let lane = super::gather_primitive(shape.lane);
        let data_bits = if matches!(shape.lane, GatherLane::I32 | GatherLane::F32) {
            32
        } else {
            64
        };
        let (offset, offset_bits) = if shape.offset_bits == 32 {
            (Primitive::I32, 32)
        } else {
            (Primitive::I64, 64)
        };
        let (mask, carrier) = match (operation.width, shape.lanes) {
            (VectorWidth::Zmm, 16) => (Primitive::I16, Type::I16),
            (VectorWidth::Zmm, _) => (Primitive::I8, Type::U16),
            _ => (Primitive::U8, Type::U16),
        };
        self.check_indexed_memory(operation, &expected, result, [lane, offset, mask])?;
        let scale = self.value(input.scale)?.runtime()?;
        let scale_shift = match self.builder.integer_bits(scale) {
            Some(1) => 0,
            Some(2) => 0x40,
            Some(4) => 0x80,
            Some(8) => 0xc0,
            _ => return Err("LLVM x86 indexed memory requires an immediate scale of 1, 2, 4 or 8"),
        };
        let mask_bits = self.value(input.mask)?.runtime()?;
        let mask_bits = if mask == Primitive::I16 {
            mask_bits
        } else {
            self.builder.convert(Convert::Zext, carrier, mask_bits)?
        };
        let registers = [
            register(data_bits * u16::from(shape.lanes)),
            register(offset_bits * u16::from(shape.offsets)),
        ];
        let assembly = encode(
            self.context.output.assembly()?,
            operation,
            registers,
            carrier,
            scale_shift,
        )?;
        let base = self.value(input.base)?.runtime()?;
        let data = self.vector_address(input.data)?;
        let data = self.pointer(data)?;
        let indices = self.vector_address(input.index)?;
        let indices = self.pointer(indices)?;
        if operation.store {
            self.builder
                .asm(assembly, &[base, mask_bits, data, indices])?;
            return Ok(Selected::Unit);
        }
        let output = self
            .allocate(result)?
            .ok_or("LLVM gather lost its result storage")?;
        let destination = self.pointer(output)?;
        self.builder
            .asm(assembly, &[base, mask_bits, data, destination, indices])?;
        Ok(Selected::Object(output))
    }

    fn check_indexed_memory(
        &self,
        operation: IndexedMemory,
        input: &Operands<TypeId>,
        result: TypeId,
        [lane, offset, mask]: [Primitive; 3],
    ) -> Result<(), &'static str> {
        let pointee = TypeId::primitive(if operation.unsigned_base {
            Primitive::U8
        } else {
            Primitive::I8
        });
        let types = self.context.types;
        let aggregates = self.context.aggregates;
        let shape = operation.shape;
        let packed = |lane, count| SimdShape::Ready {
            lane: TypeId::primitive(lane),
            count: u64::from(count),
        };
        if result
            != if operation.store {
                TypeId::UNIT
            } else {
                input.data
            }
            || input.scale != TypeId::primitive(Primitive::I32)
            || input.mask != TypeId::primitive(mask)
            || types.kind(input.base)
                != Some(Kind::Pointer {
                    mutable: operation.store,
                    pointee,
                })
            || aggregates.simd_shape(types, input.data)? != packed(lane, shape.lanes)
            || aggregates.simd_shape(types, input.index)? != packed(offset, shape.offsets)
        {
            return Err("LLVM x86 indexed memory differs from its actual signature");
        }
        let ir::Owner::Function { definition, .. } = self.body.owner else {
            return Err("LLVM x86 indexed memory requires its actual feature-bearing function");
        };
        let enabled =
            |feature| target_features::enabled_in_body(self.context.ledger, definition, feature);
        if !enabled("avx512f")? || (operation.width != VectorWidth::Zmm && !enabled("avx512vl")?) {
            return Err(
                "LLVM x86 indexed memory requires its configured AVX-512 feature and width",
            );
        }
        Ok(())
    }
}

const fn register(bits: u16) -> asm::Kind {
    match bits {
        512 => asm::Kind::WideVector(asm::Wide::Zmm),
        256 => asm::Kind::WideVector(asm::Wide::Ymm),
        _ => asm::Kind::Vector,
    }
}

fn encode(
    mut draft: asm::Draft<'_>,
    operation: IndexedMemory,
    [data, indices]: [asm::Kind; 2],
    mask: Type,
    scale_shift: u8,
) -> Result<asm::AssemblyId, &'static str> {
    draft.binding(asm::Kind::Pointer, Some(asm::Gpr::Ax), true, false, false)?;
    // Both operations consume the mask, including partially completed operations.
    draft.bind(
        asm::Kind::Mask(mask),
        Registers::Fixed(FixedRegister::Mask(1)),
        true,
        Output::Discard,
        false,
    )?;
    let (output, memory) = if operation.store {
        (Output::None, Memory::ReadWrite)
    } else {
        (Output::Snapshot, Memory::ReadOnly)
    };
    draft.bind(
        data,
        Registers::Fixed(FixedRegister::Vector(0)),
        true,
        output,
        false,
    )?;
    draft.bind(
        indices,
        Registers::Fixed(FixedRegister::Vector(1)),
        true,
        Output::None,
        false,
    )?;
    let float = matches!(operation.shape.lane, GatherLane::F32 | GatherLane::F64);
    let qword = matches!(operation.shape.lane, GatherLane::I64 | GatherLane::F64);
    let opcode = (if operation.store { 0xa0 } else { 0x90 })
        | (u8::from(float) << 1)
        | u8::from(operation.shape.offset_bits == 64);
    let w = if qword { 0xfd } else { 0x7d };
    let length = match operation.width {
        VectorWidth::Xmm => 0x09,
        VectorWidth::Ymm => 0x29,
        VectorWidth::Zmm => 0x49,
    };
    // CPPGM does not expose the VSIB form. Encode EVEX.66.0F38 with data
    // vector 0, VSIB index vector 1, writable mask K1, and base RAX.
    let sib = scale_shift | 0x08;
    draft.text(&format!(
        ".byte 0x62, 0xf2, {w:#04x}, {length:#04x}, {opcode:#04x}, 0x04, {sib:#04x}"
    ))?;
    draft.finish_memory(asm::SIDE_EFFECT, 0, 0, false, memory)
}
