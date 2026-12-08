//! Floating compares and class tests retain exact mask and MXCSR behavior.
use super::{Convert, Lower, Primitive, Selected, SimdShape, Type, TypeId, ir};
use crate::{
    lowir::{
        asm::{self, FixedRegister, Memory, Output, Registers},
        program::{MemorySpan, Operand, Value},
    },
    support::llvm_symbols::{MaskLanes, VectorMask, VectorWidth},
};

struct Inputs {
    left: ir::ValueId,
    right: Option<ir::ValueId>,
    mask: Option<ir::ValueId>,
    control: ir::ValueId,
    exceptions: Option<ir::ValueId>,
}

impl Lower<'_, '_, '_> {
    pub(super) fn vector_mask(
        &mut self,
        operation: VectorMask,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (vector, width) = super::vector_register(operation.width);
        let (lane, bits) = match operation.lanes {
            MaskLanes::Half => (Primitive::F16, 16),
            MaskLanes::Single => (Primitive::F32, 32),
            MaskLanes::Double => (Primitive::F64, 64),
        };
        let count = width / bits;
        let (mask_type, native, register) = mask_types(operation, count);
        if result != TypeId::primitive(mask_type) || parameters.len() != inputs.len() {
            return Err("LLVM floating mask differs from its checked result");
        }
        let inputs = parse_inputs(operation, parameters, inputs, result)?;
        let shape = SimdShape::Ready {
            lane: TypeId::primitive(lane),
            count,
        };
        if self
            .context
            .aggregates
            .simd_shape(self.context.types, parameters[0])?
            != shape
        {
            return Err("LLVM floating mask requires its actual lane format and width");
        }
        let control = self.mask_control(inputs.control)?;
        if !operation.class && control >= 32 {
            return Err("LLVM floating compare predicate exceeds five bits");
        }
        let sae = inputs
            .exceptions
            .map(|operand| self.mask_control(operand))
            .transpose()?;
        if !matches!(sae, None | Some(4 | 8)) {
            return Err("LLVM floating compare requires current exceptions or SAE");
        }
        let width = u64::from(register.bits() / 8);
        let slot = self.builder.object_slot(MemorySpan {
            bytes: width,
            align: u32::try_from(width).map_err(|_| "mask alignment overflow")?,
        })?;
        let output = self.builder.address(Operand::Slot(slot))?;
        let arguments = self.mask_operands(&inputs, output, native, register)?;
        let asm = encode(
            self.context.output.assembly()?,
            operation,
            vector,
            register,
            control,
            sae == Some(8),
        )?;
        self.builder.asm(asm, &arguments)?;
        let result = self.builder.load(register, Operand::Slot(slot))?;
        let result = if native == register {
            result
        } else {
            self.builder.convert(Convert::Trunc, native, result)?
        };
        Ok(Selected::Runtime(result))
    }

    fn mask_control(&self, input: ir::ValueId) -> Result<u8, &'static str> {
        let bits = self
            .builder
            .integer_bits(self.value(input)?.runtime()?)
            .ok_or("LLVM floating mask requires an actual constant control")?;
        u8::try_from(bits).map_err(|_| "LLVM floating mask control exceeds a byte")
    }

    fn mask_operands(
        &mut self,
        inputs: &Inputs,
        output: Value,
        native: Type,
        register: Type,
    ) -> Result<Vec<Value>, &'static str> {
        let mut values = Vec::with_capacity(4);
        values.push(output);
        let left = self.vector_address(inputs.left)?;
        values.push(self.pointer(left)?);
        if let Some(right) = inputs.right {
            let right = self.vector_address(right)?;
            values.push(self.pointer(right)?);
        }
        if let Some(mask) = inputs.mask {
            let mask = self.value(mask)?.runtime()?;
            values.push(if native == register {
                mask
            } else {
                self.builder.convert(Convert::Zext, register, mask)?
            });
        }
        Ok(values)
    }
}

const fn mask_types(operation: VectorMask, lanes: u64) -> (Primitive, Type, Type) {
    if !operation.class && !matches!(operation.lanes, MaskLanes::Half) {
        if !operation.scalar && lanes == 16 {
            (Primitive::I16, Type::I16, Type::I16)
        } else {
            (Primitive::I8, Type::I8, Type::I16)
        }
    } else if !operation.scalar && lanes == 32 {
        (Primitive::U32, Type::U32, Type::U32)
    } else if !operation.scalar && lanes == 16 {
        (Primitive::U16, Type::U16, Type::U16)
    } else {
        (Primitive::U8, Type::U8, Type::U16)
    }
}

fn parse_inputs(
    operation: VectorMask,
    types: &[TypeId],
    vars: &[ir::ValueId],
    mask: TypeId,
) -> Result<Inputs, &'static str> {
    let i32 = TypeId::primitive(Primitive::I32);
    let inputs = match (operation.class, operation.scalar, types, vars) {
        (true, false, &[_, control], &[left, op]) if control == i32 => Inputs {
            left,
            right: None,
            mask: None,
            control: op,
            exceptions: None,
        },
        (true, true, &[_, control, in_mask], &[left, op, selection])
            if control == i32 && in_mask == mask =>
        {
            Inputs {
                left,
                right: None,
                mask: Some(selection),
                control: op,
                exceptions: None,
            }
        }
        (false, _, &[a, b, control, in_mask], &[left, right, op, selection])
            if a == b
                && control == i32
                && in_mask == mask
                && !operation.suppresses_exceptions() =>
        {
            Inputs {
                left,
                right: Some(right),
                mask: Some(selection),
                control: op,
                exceptions: None,
            }
        }
        (false, _, &[a, b, control, in_mask, sae], &[left, right, op, selection, exceptions])
            if a == b
                && control == i32
                && in_mask == mask
                && sae == i32
                && operation.suppresses_exceptions() =>
        {
            Inputs {
                left,
                right: Some(right),
                mask: Some(selection),
                control: op,
                exceptions: Some(exceptions),
            }
        }
        _ => return Err("LLVM floating mask has a different source signature"),
    };
    Ok(inputs)
}

fn encode(
    mut draft: asm::Draft<'_>,
    operation: VectorMask,
    vector: asm::Kind,
    mask: Type,
    control: u8,
    sae: bool,
) -> Result<asm::AssemblyId, &'static str> {
    let masked = !operation.class || operation.scalar;
    draft.bind(
        asm::Kind::Mask(mask),
        Registers::Fixed(FixedRegister::Mask(2)),
        false,
        Output::Snapshot,
        true,
    )?;
    for reg in 0..if operation.class { 1 } else { 2 } {
        draft.bind(
            vector,
            Registers::Fixed(FixedRegister::Vector(reg)),
            true,
            Output::None,
            false,
        )?;
    }
    if masked {
        draft.bind(
            asm::Kind::Mask(mask),
            Registers::Fixed(FixedRegister::Mask(1)),
            true,
            Output::None,
            false,
        )?;
    }
    let (map, prefix, opcode, sources) = prefixes(operation);
    let length = match operation.width {
        VectorWidth::Xmm => 0,
        VectorWidth::Ymm => 0x20,
        VectorWidth::Zmm => 0x40,
    };
    let length = if sae { 0x10 } else { length };
    let mode = length | 0x08 | u8::from(masked);
    draft.text(&format!(".byte 0x62, {map:#04x}, {prefix:#04x}, {mode:#04x}, {opcode:#04x}, {sources:#04x}, {control:#04x}"))?;
    let raises = !operation.class && !sae;
    let properties = if raises {
        asm::SIDE_EFFECT
    } else {
        asm::DUPLICABLE
    };
    let writes = if raises { asm::MXCSR_STATUS } else { 0 };
    // Full-precision compares and class tests honor DAZ even without
    // writing status. Half inputs ignore DAZ but compares can still trap.
    let reads = if raises || !matches!(operation.lanes, MaskLanes::Half) {
        asm::MXCSR_CONTROL
    } else {
        0
    };
    draft.finish_memory(properties, reads | writes, writes, false, Memory::None)
}

const fn prefixes(operation: VectorMask) -> (u8, u8, u8, u8) {
    let (prefix, map) = match (operation.lanes, operation.class, operation.scalar) {
        (MaskLanes::Half, true, _) | (MaskLanes::Half, false, false) => (0x7c, 0xf3),
        (MaskLanes::Half, false, true) => (0x7e, 0xf3),
        (MaskLanes::Single, true, _) => (0x7d, 0xf3),
        (MaskLanes::Double, true, _) => (0xfd, 0xf3),
        (MaskLanes::Single, false, false) => (0x7c, 0xf1),
        (MaskLanes::Double, false, false) => (0xfd, 0xf1),
        (MaskLanes::Single, false, true) => (0x7e, 0xf1),
        (MaskLanes::Double, false, true) => (0xff, 0xf1),
    };
    // ModRM names k2, and either xmm0 by itself or xmm1 with the
    // non-destructive first source xmm0 in EVEX.vvvv.
    if operation.class {
        (
            map,
            prefix,
            if operation.scalar { 0x67 } else { 0x66 },
            0xd0,
        )
    } else {
        (map, prefix, 0xc2, 0xd1)
    }
}
