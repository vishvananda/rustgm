//! Rounded AVX-512 arithmetic selects the actual lane and MXCSR profile.
use super::{
    Convert, Lower, Primitive, Selected, Type, TypeId, Value, ir,
    rounded_conversions::{Rounding, shape},
    vector_register,
};
use crate::{
    lowir::asm::{self, FixedRegister, Output, Registers},
    support::llvm_symbols::{FloatLane, RoundedMath, RoundedMathKind, VectorWidth},
};

impl Lower<'_, '_, '_> {
    pub(super) fn fp_arithmetic(
        &mut self,
        operation: RoundedMath,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (register, bits) = vector_register(operation.width);
        let encoding = Encoding::new(operation, register);
        let math = self.arithmetic_inputs(operation, parameters, inputs, result, bits)?;
        let primary = self.vector_address(math.primary)?;
        let source = self.pointer(primary)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM rounded arithmetic has no result storage")?;
        let output_pointer = self.pointer(output)?;
        let mut arguments = [source; 5];
        let mut count = 1;
        if let Some((mask, merge)) = math.masked {
            let merge = self.vector_address(merge)?;
            arguments[0] = self.arithmetic_mask(mask)?;
            arguments[1] = source;
            arguments[2] = self.pointer(merge)?;
            count = 3;
        }
        arguments[count] = output_pointer;
        count += 1;
        if let Some(left) = math.left {
            let left = self.vector_address(left)?;
            arguments[count] = self.pointer(left)?;
            count += 1;
        }
        let instruction = encoding.emit(self.context.output.assembly()?, math.rounding)?;
        self.builder.asm(instruction, &arguments[..count])?;
        Ok(Selected::Object(output))
    }

    fn arithmetic_mask(&mut self, mask: ir::ValueId) -> Result<Value, &'static str> {
        let value = self.value(mask)?.runtime()?;
        self.builder.convert(Convert::Zext, Type::U16, value)
    }

    fn arithmetic_inputs(
        &self,
        operation: RoundedMath,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
        bits: u64,
    ) -> Result<Inputs, &'static str> {
        let (float, lane_bits) = match operation.lane {
            FloatLane::Half => (Primitive::F16, 16),
            FloatLane::Single => (Primitive::F32, 32),
            FloatLane::Double => (Primitive::F64, 64),
        };
        let vector = shape(float, bits / lane_bits);
        let shaped = |ty| self.context.aggregates.simd_shape(self.context.types, ty);
        if shaped(result)? != vector || parameters.len() != inputs.len() {
            return Err("LLVM rounded arithmetic differs from its actual result or argument count");
        }
        let mut inputs = parameters.iter().copied().zip(inputs.iter().copied());
        let packed = |input| match input {
            Some((ty, value)) if shaped(ty)? == vector => Ok(value),
            _ => Err("LLVM rounded arithmetic lost an actual vector"),
        };
        let first = packed(inputs.next())?;
        let (primary, left) =
            if operation.scalar || operation.operator != RoundedMathKind::SquareRoot {
                (packed(inputs.next())?, Some(first))
            } else {
                (first, None)
            };
        let masked = if operation.scalar {
            let merge = packed(inputs.next())?;
            let Some((mask_ty, mask)) = inputs.next() else {
                return Err("LLVM rounded scalar arithmetic requires a mask");
            };
            if mask_ty != TypeId::primitive(Primitive::U8) {
                return Err("LLVM rounded scalar arithmetic changed its mask width");
            }
            Some((mask, merge))
        } else {
            None
        };
        let input = inputs.next();
        if inputs.next().is_some() {
            return Err("LLVM rounded arithmetic has extra operands");
        }
        let rounding = self.arithmetic_rounding(operation, input)?;
        Ok(Inputs {
            primary,
            left,
            masked,
            rounding,
        })
    }

    fn arithmetic_rounding(
        &self,
        operation: RoundedMath,
        immediate: Option<(TypeId, ir::ValueId)>,
    ) -> Result<Rounding, &'static str> {
        let controlled = operation.scalar || operation.width == VectorWidth::Zmm;
        let value = match (controlled, immediate) {
            (true, Some((ty, value))) if ty == TypeId::primitive(Primitive::I32) => self
                .x86_i32_control(value)
                .and_then(|value| u128::try_from(value).ok())
                .ok_or("LLVM rounded arithmetic requires constant control")?,
            (false, None) => 4,
            _ => return Err("LLVM rounded arithmetic changed its exact control signature"),
        };
        let width = if operation.scalar && value != 4 {
            VectorWidth::Zmm
        } else {
            operation.width
        };
        if operation.sae() {
            Rounding::sae(width, value)
        } else {
            Rounding::new(width, value)
        }
    }
}

struct Inputs {
    primary: ir::ValueId,
    left: Option<ir::ValueId>,
    masked: Option<(ir::ValueId, ir::ValueId)>,
    rounding: Rounding,
}

struct Encoding {
    bytes: [u8; 3],
    register: asm::Kind,
    scalar: bool,
    vvvv: bool,
}

impl Encoding {
    fn new(operation: RoundedMath, register: asm::Kind) -> Self {
        use RoundedMathKind::{Add, Divide, Maximum, Minimum, Multiply, SquareRoot, Subtract};
        let (map, pp) = match (operation.lane, operation.scalar) {
            (FloatLane::Half, false) => (0xf5, 0),
            (FloatLane::Half, true) => (0xf5, 2),
            (FloatLane::Single, false) => (0xf1, 0),
            (FloatLane::Single, true) => (0xf1, 2),
            (FloatLane::Double, false) => (0xf1, 0x81),
            (FloatLane::Double, true) => (0xf1, 0x83),
        };
        let opcode = match operation.operator {
            SquareRoot => 0x51,
            Add => 0x58,
            Multiply => 0x59,
            Subtract => 0x5c,
            Minimum => 0x5d,
            Divide => 0x5e,
            Maximum => 0x5f,
        };
        let vvvv = operation.scalar || operation.operator != SquareRoot;
        let sources = if vvvv { 0x6c } else { 0x7c };
        Self {
            bytes: [map, pp | sources, opcode],
            register,
            scalar: operation.scalar,
            vvvv,
        }
    }

    fn emit(
        &self,
        mut draft: asm::Draft<'_>,
        rounding: Rounding,
    ) -> Result<asm::AssemblyId, &'static str> {
        if self.scalar {
            draft.bind(
                asm::Kind::Mask(Type::U16),
                Registers::Fixed(FixedRegister::Mask(1)),
                true,
                Output::None,
                false,
            )?;
        }
        for vector in [1, 0, 2].into_iter().take(if self.vvvv { 3 } else { 2 }) {
            let destination = vector == 0;
            draft.bind(
                self.register,
                Registers::Fixed(FixedRegister::Vector(vector)),
                !destination || self.scalar,
                if destination {
                    Output::Snapshot
                } else {
                    Output::None
                },
                destination && !self.scalar,
            )?;
        }
        let [map, pp, opcode] = self.bytes;
        let control = rounding.prefix(u8::from(self.scalar));
        draft.text(&format!(
            ".byte 0x62, {map:#04x}, {pp:#04x}, {control:#04x}, {opcode:#04x}, 0xc1"
        ))?;
        rounding.finish(draft, true)
    }
}
