//! EVEX lane transforms preserve scalar upper lanes, disabled lanes and FP status.
use super::{
    Convert, Lower, Primitive, Selected, SimdShape, Type, TypeId, ir,
    rounded_conversions::{Rounding, shape},
    vector_register,
};
use crate::{
    lowir::asm::{self, FixedRegister, Output, Registers},
    support::llvm_symbols::{FloatLane, FloatTransform, FloatTransformKind, VectorWidth},
};

impl Lower<'_, '_, '_> {
    pub(super) fn fp_transform(
        &mut self,
        operation: FloatTransform,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let plan = Plan::new(operation);
        let operands = self.fp_operands(operation, &plan, parameters, inputs, result)?;
        let mask = self.value(operands.mask)?.runtime()?;
        let mask = if plan.mask.0 == Primitive::U8 {
            self.builder.convert(Convert::Zext, plan.mask.1, mask)?
        } else {
            mask
        };
        let primary = self.vector_address(operands.primary)?;
        let merge = self.vector_address(operands.merge)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM FP transform has no result storage")?;
        let primary = self.pointer(primary)?;
        let mut arguments = [
            mask,
            primary,
            self.pointer(merge)?,
            self.pointer(output)?,
            primary,
        ];
        if let Some(value) = operands.vvvv {
            let value = self.vector_address(value)?;
            arguments[4] = self.pointer(value)?;
        }
        let opcode = plan.encode(self.context.output.assembly()?, &operands)?;
        self.builder
            .asm(opcode, &arguments[..4 + usize::from(plan.vvvv)])?;
        Ok(Selected::Object(output))
    }

    fn fp_operands(
        &mut self,
        operation: FloatTransform,
        plan: &Plan,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Operands, &'static str> {
        use FloatTransformKind::{Mantissa, Range, Reduce, RoundScale};
        if parameters.len() != inputs.len() {
            return Err("LLVM FP transform differs from its actual argument count");
        }
        let aggregates = self.context.aggregates;
        let types = self.context.types;
        if aggregates.simd_shape(types, result)? != plan.shape {
            return Err("LLVM FP transform differs from its actual result shape");
        }
        let mut pairs = parameters.iter().copied().zip(inputs.iter().copied());
        let vector = |(ty, value)| {
            if aggregates.simd_shape(types, ty)? != plan.shape {
                return Err("LLVM FP transform differs from its actual vector signature");
            }
            Ok(value)
        };
        let mut primary = vector(pairs.next().ok_or("LLVM FP transform has no input")?)?;
        let vvvv = if plan.vvvv {
            let right = vector(
                pairs
                    .next()
                    .ok_or("LLVM FP transform has no second input")?,
            )?;
            Some(std::mem::replace(&mut primary, right))
        } else {
            None
        };
        let early = operation.operation == Mantissa || !operation.scalar;
        let immediate =
            if early && matches!(operation.operation, Mantissa | Range | Reduce | RoundScale) {
                Some(self.fp_immediate(pairs.next())?)
            } else {
                None
            };
        let merge = vector(pairs.next().ok_or("LLVM FP transform has no merge input")?)?;
        let Some((mask_ty, mask)) = pairs.next() else {
            return Err("LLVM FP transform has no lane mask");
        };
        if mask_ty != TypeId::primitive(plan.mask.0) {
            return Err("LLVM FP transform changed its mask width");
        }
        let immediate = if !early && matches!(operation.operation, Range | Reduce | RoundScale) {
            Some(self.fp_immediate(pairs.next())?)
        } else {
            immediate
        };
        let control = match (plan.control, pairs.next()) {
            (Control::None, None) => 4,
            (Control::Round | Control::Sae, operand) => self.fp_immediate(operand)?,
            _ => return Err("LLVM FP transform changed its control arguments"),
        };
        if pairs.next().is_some() {
            return Err("LLVM FP transform has extra arguments");
        }
        let width = if operation.scalar && control != 4 {
            VectorWidth::Zmm
        } else {
            operation.width
        };
        let control = u128::from(control);
        let rounding = match plan.control {
            Control::Sae => Rounding::sae(width, control)?,
            Control::None | Control::Round => Rounding::new(width, control)?,
        };
        Ok(Operands {
            primary,
            vvvv,
            merge,
            mask,
            immediate,
            rounding,
        })
    }

    fn fp_immediate(&mut self, operand: Option<(TypeId, ir::ValueId)>) -> Result<u8, &'static str> {
        let Some((ty, value)) = operand else {
            return Err("LLVM FP transform requires its actual immediate");
        };
        if ty != TypeId::primitive(Primitive::I32) {
            return Err("LLVM FP transform has a non-i32 immediate");
        }
        self.builder
            .integer_bits(self.value(value)?.runtime()?)
            .and_then(|value| u8::try_from(value).ok())
            .ok_or("LLVM FP transform requires a constant byte immediate")
    }
}

#[derive(Clone, Copy)]
enum Control {
    None,
    Round,
    Sae,
}

struct Plan {
    shape: SimdShape,
    mask: (Primitive, Type),
    vector: asm::Kind,
    opcode: [u8; 3],
    control: Control,
    vvvv: bool,
    approximate: bool,
}

struct Operands {
    primary: ir::ValueId,
    vvvv: Option<ir::ValueId>,
    merge: ir::ValueId,
    mask: ir::ValueId,
    immediate: Option<u8>,
    rounding: Rounding,
}

impl Plan {
    fn new(operation: FloatTransform) -> Self {
        use FloatTransformKind::{
            Exponent, Mantissa, Range, Reciprocal, ReciprocalRoot, Reduce, RoundScale, Scale,
        };
        let (register, bits) = vector_register(operation.width);
        let (float, size, map, prefix, width) = match operation.lane {
            FloatLane::Half => (Primitive::F16, 16, 0xf6, 0, 0),
            FloatLane::Single => (Primitive::F32, 32, 0xf2, 1, 0),
            FloatLane::Double => (Primitive::F64, 64, 0xf2, 1, 0x80),
        };
        let count = bits / size;
        let mask = match count {
            32 => (Primitive::U32, Type::U32),
            16 => (Primitive::U16, Type::U16),
            _ => (Primitive::U8, Type::U16),
        };
        let scalar = u8::from(operation.scalar);
        let (map, prefix, opcode) = match operation.operation {
            Exponent => (map, 1, 0x42 + scalar),
            Mantissa => (0xf3, prefix, 0x26 + scalar),
            RoundScale => (0xf3, prefix, 0x08 + 2 * scalar + u8::from(width != 0)),
            Reduce => (0xf3, prefix, 0x56 + scalar),
            Range => (0xf3, 1, 0x50 + scalar),
            Scale => (map, 1, 0x2c + scalar),
            Reciprocal => (map, 1, 0x4c + scalar),
            ReciprocalRoot => (map, 1, 0x4e + scalar),
        };
        let approximate = matches!(operation.operation, Reciprocal | ReciprocalRoot);
        let control = if approximate || !(operation.scalar || operation.width == VectorWidth::Zmm) {
            Control::None
        } else if operation.operation == Scale {
            Control::Round
        } else {
            Control::Sae
        };
        let vvvv = operation.scalar || matches!(operation.operation, Scale | Range);
        let encoded_sources = if vvvv { 0x6c } else { 0x7c };
        Self {
            shape: shape(float, count),
            mask,
            vector: register,
            opcode: [map, width | encoded_sources | prefix, opcode],
            control,
            vvvv,
            approximate,
        }
    }

    fn encode(
        &self,
        mut draft: asm::Draft<'_>,
        operands: &Operands,
    ) -> Result<asm::AssemblyId, &'static str> {
        draft.bind(
            asm::Kind::Mask(self.mask.1),
            Registers::Fixed(FixedRegister::Mask(1)),
            true,
            Output::None,
            false,
        )?;
        draft.bind(
            self.vector,
            Registers::Fixed(FixedRegister::Vector(1)),
            true,
            Output::None,
            false,
        )?;
        draft.bind(
            self.vector,
            Registers::Fixed(FixedRegister::Vector(0)),
            true,
            Output::Snapshot,
            false,
        )?;
        if self.vvvv {
            draft.bind(
                self.vector,
                Registers::Fixed(FixedRegister::Vector(2)),
                true,
                Output::None,
                false,
            )?;
        }
        let [map, prefix, opcode] = self.opcode;
        let evex = operands.rounding.prefix(1);
        draft.text(&format!(
            ".byte 0x62, {map:#04x}, {prefix:#04x}, {evex:#04x}, {opcode:#04x}, 0xc1"
        ))?;
        if let Some(immediate) = operands.immediate {
            draft.text(&format!(", {immediate:#04x}"))?;
        }
        if self.approximate {
            draft.finish_memory(
                asm::DUPLICABLE,
                asm::MXCSR_CONTROL,
                0,
                false,
                asm::Memory::None,
            )
        } else {
            operands.rounding.finish(draft, true)
        }
    }
}
