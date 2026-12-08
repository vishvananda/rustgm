//! Rounded AVX-512 conversions keep signedness, physical widths and FP status.
use super::{
    Convert, Lower, Primitive, Selected, SimdShape, Type, TypeId, Value, ir, vector_register,
};
use crate::{
    lowir::asm::{self, FixedRegister, Memory, Output, Registers},
    support::llvm_symbols::{IntegerFloat, IntegerFloatLanes, VectorWidth},
};

impl Lower<'_, '_, '_> {
    pub(super) fn convert_integer_vector(
        &mut self,
        operation: IntegerFloat,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let format = Format::of(operation);
        let (source, bits) = vector_register(operation.source);
        let count = bits / format.integer_bits;
        let destination = match (count * format.float_bits).max(128) {
            128 => VectorWidth::Xmm,
            256 => VectorWidth::Ymm,
            512 => VectorWidth::Zmm,
            _ => return Err("LLVM integer-to-float conversion has an invalid result width"),
        };
        let (target, physical_bits) = vector_register(destination);
        let shaped = |ty| self.context.aggregates.simd_shape(self.context.types, ty);
        let result_shape = shape(format.float, physical_bits / format.float_bits);
        if shaped(result)? != result_shape {
            return Err("LLVM integer-to-float conversion differs from its actual result");
        }
        let (integer, input, rounding, merge) = match (parameters, inputs, operation.masked) {
            (&[integer, control], &[input, rounding], false)
                if control == TypeId::primitive(Primitive::I32) =>
            {
                let rounding = self
                    .builder
                    .integer_bits(self.value(rounding)?.runtime()?)
                    .ok_or(
                        "LLVM integer-to-float conversion requires a constant rounding control",
                    )?;
                (integer, input, rounding, None)
            }
            (&[integer, merge, mask], &[input, passthrough, lanes], true)
                if mask == TypeId::primitive(Primitive::U8) && shaped(merge)? == result_shape =>
            {
                (integer, input, 4, Some((passthrough, lanes)))
            }
            _ => return Err("LLVM integer-to-float conversion differs from its actual operands"),
        };
        if shaped(integer)? != shape(format.integer, count) {
            return Err("LLVM integer-to-float conversion differs from its actual integer shape");
        }
        let rounding = Rounding::new(operation.source, rounding)?;
        let input = self.vector_address(input)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM float vector has no result storage")?;
        let source_ptr = self.pointer(input)?;
        let target_ptr = self.pointer(output)?;
        let assembly = encode(
            self.context.output.assembly()?,
            format.opcode,
            source,
            target,
            rounding,
            operation.masked,
        )?;
        if let Some((passthrough, lanes)) = merge {
            let mask = self.widen_conversion_mask(lanes)?;
            let passthrough = self.vector_address(passthrough)?;
            let arguments = [mask, source_ptr, self.pointer(passthrough)?, target_ptr];
            self.builder.asm(assembly, &arguments)?;
        } else {
            self.builder.asm(assembly, &[source_ptr, target_ptr])?;
        }
        Ok(Selected::Object(output))
    }

    fn widen_conversion_mask(&mut self, mask: ir::ValueId) -> Result<Value, &'static str> {
        let mask = self.value(mask)?.runtime()?;
        self.builder.convert(Convert::Zext, Type::U16, mask)
    }
}

pub(super) const fn shape(lane: Primitive, count: u64) -> SimdShape {
    SimdShape::Ready {
        lane: TypeId::primitive(lane),
        count,
    }
}

struct Format {
    integer: Primitive,
    integer_bits: u64,
    float: Primitive,
    float_bits: u64,
    opcode: [u8; 3],
}

impl Format {
    const fn of(operation: IntegerFloat) -> Self {
        use IntegerFloatLanes::{
            DoublewordHalf, DoublewordSingle, QuadwordDouble, QuadwordHalf, QuadwordSingle,
            WordHalf,
        };
        let (integer_bits, float, float_bits) = match operation.lanes {
            WordHalf => (16, Primitive::F16, 16),
            DoublewordHalf => (32, Primitive::F16, 16),
            QuadwordHalf => (64, Primitive::F16, 16),
            DoublewordSingle => (32, Primitive::F32, 32),
            QuadwordSingle => (64, Primitive::F32, 32),
            QuadwordDouble => (64, Primitive::F64, 64),
        };
        let (integer, wide) = match (integer_bits, operation.unsigned) {
            (16, false) => (Primitive::I16, 0),
            (16, true) => (Primitive::U16, 0),
            (32, false) => (Primitive::I32, 0),
            (32, true) => (Primitive::U32, 0),
            (_, false) => (Primitive::I64, 0x80),
            (_, true) => (Primitive::U64, 0x80),
        };
        let map = if float_bits == 16 { 0xf5 } else { 0xf1 };
        let (prefix, instruction) = match (operation.lanes, operation.unsigned) {
            (WordHalf, false) => (2, 0x7d),
            (WordHalf, true) => (3, 0x7d),
            (QuadwordDouble, false) => (2, 0xe6),
            (QuadwordDouble, true) => (2, 0x7a),
            (_, false) => (0, 0x5b),
            (_, true) => (3, 0x7a),
        };
        Self {
            integer,
            integer_bits,
            float,
            float_bits,
            opcode: [map, wide | 0x7c | prefix, instruction],
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Rounding {
    prefix: u8,
    embedded: bool,
}

impl Rounding {
    pub(super) fn new(width: VectorWidth, control: u128) -> Result<Self, &'static str> {
        let (length, embedded) = match (width, control) {
            (VectorWidth::Xmm, 4) => (0, false),
            (VectorWidth::Ymm, 4) => (0x20, false),
            (VectorWidth::Zmm, 4) => (0x40, false),
            (VectorWidth::Zmm, 8) => (0x10, true),
            (VectorWidth::Zmm, 9) => (0x30, true),
            (VectorWidth::Zmm, 10) => (0x50, true),
            (VectorWidth::Zmm, 11) => (0x70, true),
            _ => return Err("LLVM packed conversion changed its permitted rounding mode"),
        };
        Ok(Self {
            prefix: length | 8,
            embedded,
        })
    }

    pub(super) fn sae(width: VectorWidth, control: u128) -> Result<Self, &'static str> {
        if !matches!(control, 4 | 8) {
            return Err("LLVM packed conversion requires current control or SAE");
        }
        Self::new(width, control)
    }

    pub(super) const fn prefix(self, mask: u8) -> u8 {
        self.prefix | mask
    }

    pub(super) fn finish(
        self,
        draft: asm::Draft<'_>,
        floating_input: bool,
    ) -> Result<asm::AssemblyId, &'static str> {
        if self.embedded {
            let reads = if floating_input {
                asm::MXCSR_CONTROL
            } else {
                0
            };
            draft.finish_memory(asm::DUPLICABLE, reads, 0, false, Memory::None)
        } else {
            draft.finish_memory(
                asm::SIDE_EFFECT,
                asm::MXCSR_CONTROL | asm::MXCSR_STATUS,
                asm::MXCSR_STATUS,
                false,
                Memory::None,
            )
        }
    }
}

fn encode(
    mut draft: asm::Draft<'_>,
    [map, mode, opcode]: [u8; 3],
    source: asm::Kind,
    destination: asm::Kind,
    rounding: Rounding,
    masked: bool,
) -> Result<asm::AssemblyId, &'static str> {
    if masked {
        draft.bind(
            asm::Kind::Mask(Type::U16),
            Registers::Fixed(FixedRegister::Mask(1)),
            true,
            Output::None,
            false,
        )?;
    }
    draft.bind(
        source,
        Registers::Fixed(FixedRegister::Vector(1)),
        true,
        Output::None,
        false,
    )?;
    draft.bind(
        destination,
        Registers::Fixed(FixedRegister::Vector(0)),
        masked,
        Output::Snapshot,
        !masked,
    )?;
    draft.text(&format!(
        ".byte 0x62, {map:#04x}, {mode:#04x}, {:#04x}, {opcode:#04x}, 0xc1",
        rounding.prefix(u8::from(masked))
    ))?;
    rounding.finish(draft, false)
}
