//! Floating conversion separates the physical vector widths from the result lanes.
use super::{Convert, Lower, Primitive, Selected, Type, TypeId, Value, ir, vector_register};
use crate::{
    lowir::asm::{self, FixedRegister, Output, Registers},
    support::llvm_symbols::{FloatCast, FloatCastKind, VectorWidth},
};
use core::fmt::Write as _;

use super::rounded_conversions::{Rounding, shape};

struct Encoding {
    source: Primitive,
    target: Primitive,
    bytes: [u8; 3],
}

impl Encoding {
    const fn new(operation: FloatCast) -> Self {
        use FloatCastKind::{
            DoubleHalf, DoubleSingle, HalfBitsSingle, HalfDouble, HalfSingle, SingleDouble,
            SingleHalf, SingleHalfBits,
        };
        use Primitive::{F16, F32, F64, I16};
        // Changes to EVEX.pp or the opcode are semantic for the scalar forms.
        let (source, target, map, mode, opcode) = match (operation.kind, operation.scalar) {
            (DoubleSingle, false) => (F64, F32, 1, 0x81, 0x5a),
            (DoubleSingle, true) => (F64, F32, 1, 0x83, 0x5a),
            (SingleDouble, false) => (F32, F64, 1, 0, 0x5a),
            (SingleDouble, true) => (F32, F64, 1, 2, 0x5a),
            (DoubleHalf, false) => (F64, F16, 5, 0x81, 0x5a),
            (DoubleHalf, true) => (F64, F16, 5, 0x83, 0x5a),
            (HalfDouble, false) => (F16, F64, 5, 0, 0x5a),
            (HalfDouble, true) => (F16, F64, 5, 2, 0x5a),
            (SingleHalf, false) => (F32, F16, 5, 1, 0x1d),
            (SingleHalf, true) => (F32, F16, 5, 0, 0x1d),
            (HalfSingle, false) => (F16, F32, 6, 1, 0x13),
            (HalfSingle, true) => (F16, F32, 6, 0, 0x13),
            (HalfBitsSingle, _) => (I16, F32, 2, 1, 0x13),
            (SingleHalfBits, _) => (F32, I16, 3, 1, 0x1d),
        };
        Self {
            source,
            target,
            bytes: [0xf0 | map, mode, opcode],
        }
    }

    const fn widths(&self, operation: FloatCast) -> (VectorWidth, VectorWidth, u64) {
        if operation.scalar {
            return (VectorWidth::Xmm, VectorWidth::Xmm, 1);
        }
        let from = bits(self.source);
        let to = bits(self.target);
        let active = vector_register(operation.width).1 / if from > to { from } else { to };
        (
            rounded_width(active * from),
            rounded_width(active * to),
            active,
        )
    }
}

#[derive(Clone, Copy)]
struct Operands {
    source: ir::ValueId,
    upper: Option<ir::ValueId>,
    mask: Option<(TypeId, ir::ValueId)>,
    merge: Option<ir::ValueId>,
    control: Option<(TypeId, ir::ValueId)>,
}

fn locate(
    parameters: &[TypeId],
    values: &[ir::ValueId],
    operation: FloatCast,
    control: bool,
) -> Result<Operands, &'static str> {
    use FloatCastKind::SingleHalfBits;
    let mut pairs = parameters.iter().copied().zip(values.iter().copied());
    let mut next = || {
        pairs
            .next()
            .ok_or("LLVM floating conversion lost a typed operand")
    };
    let upper = operation.scalar.then(&mut next).transpose()?;
    let source = next()?.1;
    let immediate_first = operation.kind == SingleHalfBits;
    let mut rounding = (control && immediate_first).then(&mut next).transpose()?;
    let merge = operation.masked.then(&mut next).transpose()?;
    let mask = operation.masked.then(&mut next).transpose()?;
    if control && !immediate_first {
        rounding = Some(next()?);
    }
    if pairs.next().is_some() || parameters.len() != values.len() {
        return Err("LLVM floating conversion changed its operand inventory");
    }
    Ok(Operands {
        source,
        upper: upper.map(|(_, value)| value),
        mask,
        merge: merge.map(|(_, value)| value),
        control: rounding,
    })
}

impl Lower<'_, '_, '_> {
    pub(super) fn fp_cast(
        &mut self,
        operation: FloatCast,
        parameters: &[TypeId],
        values: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let encoding = Encoding::new(operation);
        let (from, to, active) = encoding.widths(operation);
        let legacy = operation.kind == FloatCastKind::SingleHalfBits;
        let operands = locate(
            parameters,
            values,
            operation,
            operation.scalar || operation.width == VectorWidth::Zmm || legacy,
        )?;
        self.check_fp_cast_shape(result, encoding.target, to)?;
        self.check_fp_cast_shape(self.input_type(operands.source)?, encoding.source, from)?;
        for operand in [operands.upper, operands.merge].into_iter().flatten() {
            self.check_fp_cast_shape(self.input_type(operand)?, encoding.target, to)?;
        }
        let (rounding, immediate) = self.fp_cast_control(operation, operands.control, legacy)?;
        let mask = self.fp_cast_mask(operands.mask, active)?;
        let from = vector_register(from).0;
        let to = vector_register(to).0;
        let assembly = encode(
            self.context.output.assembly()?,
            operation,
            encoding.bytes,
            [from, to],
            rounding,
            immediate,
        )?;
        self.fp_cast_operands(operands, mask, result, assembly)
    }

    fn check_fp_cast_shape(
        &self,
        ty: TypeId,
        lane: Primitive,
        width: VectorWidth,
    ) -> Result<(), &'static str> {
        let count = vector_register(width).1 / bits(lane);
        if self.context.aggregates.simd_shape(self.context.types, ty)? != shape(lane, count) {
            return Err("LLVM floating conversion changed its selected lane signature");
        }
        Ok(())
    }

    fn fp_cast_mask(
        &mut self,
        mask: Option<(TypeId, ir::ValueId)>,
        active: u64,
    ) -> Result<Option<Value>, &'static str> {
        let Some((ty, value)) = mask else {
            return Ok(None);
        };
        let small = active <= 8;
        if ty != TypeId::primitive(if small { Primitive::U8 } else { Primitive::U16 }) {
            return Err("LLVM floating conversion changed its mask width");
        }
        let value = self.value(value)?.runtime()?;
        let value = if small {
            self.builder.convert(Convert::Zext, Type::U16, value)?
        } else {
            value
        };
        Ok(Some(value))
    }

    fn fp_cast_control(
        &self,
        operation: FloatCast,
        control: Option<(TypeId, ir::ValueId)>,
        legacy: bool,
    ) -> Result<(Rounding, Option<u8>), &'static str> {
        let control = if let Some((ty, value)) = control {
            if ty != TypeId::primitive(Primitive::I32) {
                return Err("LLVM floating conversion control must be i32");
            }
            self.x86_i32_control(value)
                .and_then(|n| u8::try_from(n).ok())
                .ok_or("LLVM floating conversion requires constant control")?
        } else {
            4
        };
        if legacy {
            let rounding = match control {
                0..=4 => Rounding::new(operation.width, 4)?,
                8..=12 if operation.width == VectorWidth::Zmm => Rounding::sae(operation.width, 8)?,
                _ => return Err("LLVM half-bit conversion changed its supported immediate"),
            };
            return Ok((rounding, Some(control & 7)));
        }
        let width = if operation.scalar && control != 4 {
            VectorWidth::Zmm
        } else {
            operation.width
        };
        let rounding = match operation.kind {
            FloatCastKind::DoubleSingle | FloatCastKind::DoubleHalf | FloatCastKind::SingleHalf => {
                Rounding::new(width, u128::from(control))?
            }
            _ => Rounding::sae(width, u128::from(control))?,
        };
        Ok((rounding, None))
    }

    fn fp_cast_operands(
        &mut self,
        operands: Operands,
        mask: Option<Value>,
        result: TypeId,
        assembly: asm::AssemblyId,
    ) -> Result<Selected, &'static str> {
        let output = self
            .allocate(result)?
            .ok_or("LLVM floating conversion has no result storage")?;
        let source = self.vector_address(operands.source)?;
        let source = self.pointer(source)?;
        let upper = if let Some(upper) = operands.upper {
            let upper = self.vector_address(upper)?;
            self.pointer(upper)?
        } else {
            source
        };
        let target = self.pointer(output)?;
        let merge = if let Some(merge) = operands.merge {
            let merge = self.vector_address(merge)?;
            self.pointer(merge)?
        } else {
            target
        };
        let arguments = [mask.unwrap_or(merge), merge, target, source, upper];
        let start = if mask.is_some() { 0 } else { 2 };
        let end = if operands.upper.is_some() { 5 } else { 4 };
        self.builder.asm(assembly, &arguments[start..end])?;
        Ok(Selected::Object(output))
    }
}

fn encode(
    mut draft: asm::Draft<'_>,
    operation: FloatCast,
    [map, mode, opcode]: [u8; 3],
    [source, target]: [asm::Kind; 2],
    rounding: Rounding,
    immediate: Option<u8>,
) -> Result<asm::AssemblyId, &'static str> {
    if operation.masked {
        draft.bind(
            asm::Kind::Mask(Type::U16),
            Registers::Fixed(FixedRegister::Mask(1)),
            true,
            Output::None,
            false,
        )?;
    }
    draft.bind(
        target,
        Registers::Fixed(FixedRegister::Vector(0)),
        operation.masked,
        Output::Snapshot,
        false,
    )?;
    draft.bind(
        source,
        Registers::Fixed(FixedRegister::Vector(1)),
        true,
        Output::None,
        false,
    )?;
    let (vvvv, modrm) = if operation.scalar {
        draft.bind(
            target,
            Registers::Fixed(FixedRegister::Vector(2)),
            true,
            Output::None,
            false,
        )?;
        (0x6c, 0xc1)
    } else {
        (0x7c, if immediate.is_some() { 0xc8 } else { 0xc1 })
    };
    let mut instruction = if operation.masked {
        format!(
            ".byte 0x62, {map:#04x}, {:#04x}, {:#04x}, {opcode:#04x}, {modrm:#04x}",
            mode | vvvv,
            rounding.prefix(1)
        )
    } else {
        let vex = if operation.width == VectorWidth::Ymm {
            0x7d
        } else {
            0x79
        };
        format!(".byte 0xc4, 0xe3, {vex:#04x}, {opcode:#04x}, {modrm:#04x}")
    };
    if let Some(immediate) = immediate {
        write!(&mut instruction, ", {immediate:#04x}")
            .map_err(|_| "cannot encode half conversion immediate")?;
    }
    draft.text(&instruction)?;
    rounding.finish(draft, true)
}

const fn bits(lane: Primitive) -> u64 {
    match lane {
        Primitive::F32 => 32,
        Primitive::F64 => 64,
        _ => 16,
    }
}

const fn rounded_width(bits: u64) -> VectorWidth {
    match bits {
        0..=128 => VectorWidth::Xmm,
        129..=256 => VectorWidth::Ymm,
        _ => VectorWidth::Zmm,
    }
}
