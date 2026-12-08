//! Fused arithmetic retains the addend, exception mode and physical lane grouping.
use super::{
    Convert, Lower, Primitive, Selected, Type, TypeId, Value, ir,
    rounded_conversions::{Rounding, shape},
    vector_register,
};
use crate::{
    lowir::{
        asm::{self, FixedRegister, Output, Registers},
        program::Operand,
    },
    support::llvm_symbols::{ComplexHalf, ComplexHalfKind, FloatLane, FusedMath, VectorWidth},
};

impl Lower<'_, '_, '_> {
    pub(super) fn fp_fused(
        &mut self,
        operation: FusedMath,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[left, right, addend, control_ty], &[a, b, c, control]) = (parameters, inputs) else {
            return Err("LLVM fused arithmetic requires three inputs and rounding control");
        };
        let (lane, bits, word, map, pp) = match operation.lane {
            FloatLane::Half => (Primitive::F16, 16, Type::U32, 0xf6, 1),
            FloatLane::Single => (Primitive::F32, 32, Type::F32, 0xf2, 1),
            FloatLane::Double => (Primitive::F64, 64, Type::F64, 0xf2, 0x81),
        };
        for ty in [left, right, addend, result] {
            let valid = if operation.scalar {
                ty == TypeId::primitive(lane)
            } else {
                self.context.aggregates.simd_shape(self.context.types, ty)?
                    == shape(lane, 512 / bits)
            };
            if !valid {
                return Err(
                    "LLVM fused arithmetic differs from its actual scalar or vector signature",
                );
            }
        }
        let width = if operation.scalar {
            VectorWidth::Xmm
        } else {
            VectorWidth::Zmm
        };
        let rounding = self.fused_control(width, operation.scalar, Some((control_ty, control)))?;
        let opcode = if operation.alternating {
            0xb6
        } else {
            0xb8 + u8::from(operation.scalar)
        };
        let kind = if operation.scalar {
            asm::Kind::VectorScalar(word)
        } else {
            vector_register(width).0
        };
        let encoding = Encoding {
            kind,
            bytes: [map, 0x6c | pp, opcode],
            mask: None,
        };
        let assembly = encoding.emit(self.context.output.assembly()?, rounding)?;
        if operation.scalar {
            return self.fused_scalar([a, b, c], result, word, assembly);
        }
        self.fused_vectors([a, b, c], None, result, assembly)
    }

    pub(super) fn fp_complex(
        &mut self,
        operation: ComplexHalf,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let ([left, right, passthrough, mask, rounding @ ..], [a, b, c, selection, control @ ..]) =
            (parameters, inputs)
        else {
            return Err("LLVM complex arithmetic requires two inputs, a merge and a mask");
        };
        let (kind, bits) = vector_register(operation.width);
        let pairs = bits / 32;
        let mask_ty = if pairs == 16 {
            Primitive::U16
        } else {
            Primitive::U8
        };
        if *mask != TypeId::primitive(mask_ty) {
            return Err("LLVM complex arithmetic changed its pair mask width");
        }
        for ty in [*left, *right, *passthrough, result] {
            // Original stdarch carries one pair of FP16 payloads in each f32 lane.
            if self.context.aggregates.simd_shape(self.context.types, ty)?
                != shape(Primitive::F32, pairs)
            {
                return Err("LLVM complex arithmetic differs from its actual pair carrier");
            }
        }
        let rounding = match (rounding, control) {
            ([], []) => None,
            ([ty], [value]) => Some((*ty, *value)),
            _ => return Err("LLVM complex arithmetic changed its rounding operand"),
        };
        let rounding = self.fused_control(operation.width, operation.scalar, rounding)?;
        let raw_mask = self.value(*selection)?.runtime()?;
        let mask = if mask_ty == Primitive::U8 {
            self.builder.convert(Convert::Zext, Type::U16, raw_mask)?
        } else {
            raw_mask
        };
        use ComplexHalfKind::{Accumulate, ConjugateAccumulate, ConjugateMultiply, Multiply};
        let (pp, opcode) = match operation.kind {
            Multiply => (2, 0xd6),
            ConjugateMultiply => (3, 0xd6),
            Accumulate => (2, 0x56),
            ConjugateAccumulate => (3, 0x56),
        };
        let encoding = Encoding {
            kind,
            bytes: [0xf6, 0x6c | pp, opcode + u8::from(operation.scalar)],
            mask: Some(if operation.zero { 0x81 } else { 1 }),
        };
        let assembly = encoding.emit(self.context.output.assembly()?, rounding)?;
        self.fused_vectors([*a, *b, *c], Some(mask), result, assembly)
    }

    fn fused_control(
        &self,
        width: VectorWidth,
        scalar: bool,
        control: Option<(TypeId, ir::ValueId)>,
    ) -> Result<Rounding, &'static str> {
        let value = match (scalar || width == VectorWidth::Zmm, control) {
            (true, Some((ty, value))) if ty == TypeId::primitive(Primitive::I32) => self
                .x86_i32_control(value)
                .and_then(|bits| u128::try_from(bits).ok())
                .ok_or("LLVM fused arithmetic requires constant control")?,
            (false, None) => 4,
            _ => return Err("LLVM fused arithmetic changed its exact control signature"),
        };
        let width = if scalar && value != 4 {
            VectorWidth::Zmm
        } else {
            width
        };
        Rounding::new(width, value)
    }

    fn fused_vectors(
        &mut self,
        [a, b, c]: [ir::ValueId; 3],
        mask: Option<Value>,
        result: TypeId,
        assembly: asm::AssemblyId,
    ) -> Result<Selected, &'static str> {
        let a = self.vector_address(a)?;
        let b = self.vector_address(b)?;
        let c = self.vector_address(c)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM fused vector has no result storage")?;
        let c = self.pointer(c)?;
        let values = [
            mask.unwrap_or(c),
            c,
            self.pointer(output)?,
            self.pointer(b)?,
            self.pointer(a)?,
        ];
        self.builder
            .asm(assembly, &values[usize::from(mask.is_none())..])?;
        Ok(Selected::Object(output))
    }

    fn fused_scalar(
        &mut self,
        [a, b, c]: [ir::ValueId; 3],
        result: TypeId,
        native: Type,
        assembly: asm::AssemblyId,
    ) -> Result<Selected, &'static str> {
        let output = Operand::Slot(self.builder.slot(native)?);
        let pointer = self.builder.address(output)?;
        let arguments = [
            self.fused_scalar_input(c)?,
            pointer,
            self.fused_scalar_input(b)?,
            self.fused_scalar_input(a)?,
        ];
        self.builder.asm(assembly, &arguments)?;
        let bits = self.builder.load(native, output)?;
        if native != Type::U32 {
            return Ok(Selected::Runtime(bits));
        }
        let output = self
            .allocate(result)?
            .ok_or("LLVM fused half scalar has no result storage")?;
        let bits = self.builder.convert(Convert::Trunc, Type::U16, bits)?;
        self.builder.store(bits, output.operand)?;
        Ok(Selected::Object(output))
    }

    fn fused_scalar_input(&mut self, source: ir::ValueId) -> Result<Value, &'static str> {
        match self.value(source)? {
            Selected::Object(half) => {
                let bits = self.builder.load(Type::U16, half.operand)?;
                self.builder.convert(Convert::Zext, Type::U32, bits)
            }
            scalar => scalar.runtime(),
        }
    }
}

struct Encoding {
    kind: asm::Kind,
    bytes: [u8; 3],
    mask: Option<u8>,
}

impl Encoding {
    fn emit(
        self,
        mut draft: asm::Draft<'_>,
        rounding: Rounding,
    ) -> Result<asm::AssemblyId, &'static str> {
        if self.mask.is_some() {
            draft.bind(
                asm::Kind::Mask(Type::U16),
                Registers::Fixed(FixedRegister::Mask(1)),
                true,
                Output::None,
                false,
            )?;
        }
        // Distinct registers are mandatory for complex arithmetic. VVVV is
        // source A, ModRM.r/m is source B, and ModRM.reg holds C or the merge.
        for number in [0, 1, 2] {
            let output = if number == 0 {
                Output::Snapshot
            } else {
                Output::None
            };
            draft.bind(
                self.kind,
                Registers::Fixed(FixedRegister::Vector(number)),
                true,
                output,
                false,
            )?;
        }
        let [map, mode, opcode] = self.bytes;
        let control = rounding.prefix(self.mask.unwrap_or(0));
        draft.text(&format!(
            ".byte 0x62, {map:#04x}, {mode:#04x}, {control:#04x}, {opcode:#04x}, 0xc1"
        ))?;
        rounding.finish(draft, true)
    }
}
