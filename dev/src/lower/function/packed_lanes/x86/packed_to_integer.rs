//! AVX-512 packed FP conversions update only enabled integer lanes and FP status.
use super::{
    Convert, Lower, Primitive, Selected, Type, TypeId, ir,
    rounded_conversions::{Rounding, shape},
    vector_register,
};
use crate::{
    lowir::asm::{self, FixedRegister, Output, Registers},
    support::llvm_symbols::{FloatInteger, FloatIntegerInput, FloatIntegerOutput, VectorWidth},
};

impl Lower<'_, '_, '_> {
    pub(super) fn convert_float_vector(
        &mut self,
        operation: FloatInteger,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let format = Format::new(operation);
        let (
            [float, merge, mask_ty, immediate @ ..],
            [input, passthrough, selection, control @ ..],
        ) = (parameters, inputs)
        else {
            return Err("LLVM float-to-integer conversion requires a source, merge and mask");
        };
        let shaped = |ty| self.context.aggregates.simd_shape(self.context.types, ty);
        let (mask, register) = format.mask();
        if *mask_ty != TypeId::primitive(mask)
            || shaped(*float)? != shape(format.float, format.source_bits / format.float_bits)
            || shaped(*merge)? != shape(format.merge, format.destination_count())
            || shaped(result)? != shape(format.integer, format.destination_count())
        {
            return Err("LLVM float-to-integer conversion differs from its actual signature");
        }
        let rounding = self.float_integer_rounding(operation, immediate, control)?;
        let mask_value = self.value(*selection)?.runtime()?;
        let mask_value = if mask == Primitive::U8 {
            self.builder.convert(Convert::Zext, register, mask_value)?
        } else {
            mask_value
        };
        let source = self.vector_address(*input)?;
        let merge = self.vector_address(*passthrough)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM integer vector has no result storage")?;
        let arguments = [
            mask_value,
            self.pointer(source)?,
            self.pointer(merge)?,
            self.pointer(output)?,
        ];
        let assembly = format.encode(self.context.output.assembly()?, register, rounding)?;
        self.builder.asm(assembly, &arguments)?;
        Ok(Selected::Object(output))
    }

    fn float_integer_rounding(
        &mut self,
        operation: FloatInteger,
        immediate: &[TypeId],
        control: &[ir::ValueId],
    ) -> Result<Rounding, &'static str> {
        let value = match (operation.width, immediate, control) {
            (VectorWidth::Xmm | VectorWidth::Ymm, [], []) => 4,
            (VectorWidth::Zmm, [ty], [value]) if *ty == TypeId::primitive(Primitive::I32) => self
                .builder
                .integer_bits(self.value(*value)?.runtime()?)
                .ok_or("LLVM float-to-integer conversion requires a constant rounding control")?,
            _ => return Err("LLVM float-to-integer conversion changed its rounding operand"),
        };
        if operation.truncate
            || (operation.input, operation.output, operation.unsigned)
                == (FloatIntegerInput::Half, FloatIntegerOutput::Word, true)
        {
            Rounding::sae(operation.width, value)
        } else {
            Rounding::new(operation.width, value)
        }
    }
}

struct Format {
    float: Primitive,
    float_bits: u64,
    integer: Primitive,
    integer_bits: u64,
    merge: Primitive,
    source_bits: u64,
    destination_bits: u64,
    active_lanes: u64,
    opcode: [u8; 3],
}

impl Format {
    fn new(operation: FloatInteger) -> Self {
        use FloatIntegerInput::{Double, Half, Single};
        use FloatIntegerOutput::{Doubleword, Quadword, Word};
        let (float, float_bits) = match operation.input {
            Half => (Primitive::F16, 16),
            Single => (Primitive::F32, 32),
            Double => (Primitive::F64, 64),
        };
        let (signed, unsigned, integer_bits) = match operation.output {
            Word => (Primitive::I16, Primitive::U16, 16),
            Doubleword => (Primitive::I32, Primitive::U32, 32),
            Quadword => (Primitive::I64, Primitive::U64, 64),
        };
        let integer = if operation.unsigned { unsigned } else { signed };
        // The pinned double-to-unsigned-dword truncation declares its merge as
        // signed. Its raw bits still merge into the unsigned result unchanged.
        let merge = if (operation.input, operation.output, operation.truncate)
            == (Double, Doubleword, true)
        {
            signed
        } else {
            integer
        };
        let active_lanes = vector_register(operation.width).1 / float_bits.max(integer_bits);
        Self {
            float,
            float_bits,
            integer,
            integer_bits,
            merge,
            source_bits: (active_lanes * float_bits).max(128),
            destination_bits: (active_lanes * integer_bits).max(128),
            active_lanes,
            opcode: opcode(operation),
        }
    }

    const fn destination_count(&self) -> u64 {
        self.destination_bits / self.integer_bits
    }

    const fn mask(&self) -> (Primitive, Type) {
        if self.active_lanes <= 8 {
            (Primitive::U8, Type::U16)
        } else if self.active_lanes <= 16 {
            (Primitive::U16, Type::U16)
        } else {
            (Primitive::U32, Type::U32)
        }
    }

    fn encode(
        &self,
        mut draft: asm::Draft<'_>,
        mask: Type,
        rounding: Rounding,
    ) -> Result<asm::AssemblyId, &'static str> {
        draft.bind(
            asm::Kind::Mask(mask),
            Registers::Fixed(FixedRegister::Mask(1)),
            true,
            Output::None,
            false,
        )?;
        draft.bind(
            register(self.source_bits)?,
            Registers::Fixed(FixedRegister::Vector(1)),
            true,
            Output::None,
            false,
        )?;
        draft.bind(
            register(self.destination_bits)?,
            Registers::Fixed(FixedRegister::Vector(0)),
            true,
            Output::Snapshot,
            false,
        )?;
        let [map, mode, opcode] = self.opcode;
        draft.text(&format!(
            ".byte 0x62, {map:#04x}, {mode:#04x}, {:#04x}, {opcode:#04x}, 0xc1",
            rounding.prefix(1)
        ))?;
        rounding.finish(draft, true)
    }
}

fn register(bits: u64) -> Result<asm::Kind, &'static str> {
    let width = match bits {
        128 => VectorWidth::Xmm,
        256 => VectorWidth::Ymm,
        512 => VectorWidth::Zmm,
        _ => return Err("invalid packed conversion register width"),
    };
    Ok(vector_register(width).0)
}

fn opcode(operation: FloatInteger) -> [u8; 3] {
    use FloatIntegerOutput::{Doubleword, Quadword, Word};
    let (map, wide) = match operation.input {
        FloatIntegerInput::Half => (0xf5, 0),
        FloatIntegerInput::Single => (0xf1, 0),
        FloatIntegerInput::Double => (0xf1, 0x80),
    };
    let truncate = u8::from(operation.truncate);
    let (prefix, encoding) = match (
        operation.output,
        operation.unsigned,
        wide,
        operation.truncate,
    ) {
        (Word, unsigned, _, _) => (u8::from(!unsigned), 0x7d - truncate),
        (Quadword, unsigned, _, _) => (1, if unsigned { 0x79 } else { 0x7b } - truncate),
        (Doubleword, true, _, _) => (0, 0x79 - truncate),
        (Doubleword, false, 0, truncate) => (if truncate { 2 } else { 1 }, 0x5b),
        (Doubleword, false, _, truncate) => (if truncate { 1 } else { 3 }, 0xe6),
    };
    [map, wide | 0x7c | prefix, encoding]
}
