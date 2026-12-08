//! Native AVX-512 scalar conversions keep the signed GPR and vector lanes distinct.
use super::{
    Lower, Primitive, Selected, Type, TypeId, ir,
    rounded_conversions::{Rounding, shape},
};
use crate::{
    lowir::asm::{self, FixedRegister, Gpr, Output, Registers},
    support::llvm_symbols::{FloatLane, GprConversion, GprConversionKind, VectorWidth},
};

impl Lower<'_, '_, '_> {
    pub(super) fn gpr_conversion(
        &mut self,
        operation: GprConversion,
        parameters: &[TypeId],
        values: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let plan = Plan::new(operation);
        match operation.kind {
            GprConversionKind::ToInteger { truncate } => {
                let (&[input, ctl], &[value, control]) = (parameters, values) else {
                    return Err("LLVM scalar float conversion requires the source and control");
                };
                if result != plan.integer || !plan.vector(self, input)? {
                    return Err(
                        "LLVM scalar float conversion changed its selected input or result",
                    );
                }
                let rounding = self.gpr_rounding(ctl, control, truncate)?;
                self.gpr_from_float(&plan, value, result, rounding)
            }
            GprConversionKind::FromInteger => {
                let (&[upper, integer, ctl], &[upper_value, scalar, control]) =
                    (parameters, values)
                else {
                    return Err(
                        "LLVM scalar integer conversion requires upper lanes, value and control",
                    );
                };
                if upper != result || integer != plan.integer || !plan.vector(self, result)? {
                    return Err(
                        "LLVM scalar integer conversion changed its selected input or result",
                    );
                }
                let rounding = self.gpr_rounding(ctl, control, false)?;
                self.gpr_into_float(&plan, [upper_value, scalar], result, rounding)
            }
        }
    }

    fn gpr_rounding(
        &self,
        ty: TypeId,
        value: ir::ValueId,
        truncate: bool,
    ) -> Result<Rounding, &'static str> {
        if ty != TypeId::primitive(Primitive::I32) {
            return Err("LLVM scalar conversion control must be i32");
        }
        let control = self
            .x86_i32_control(value)
            .and_then(|n| u128::try_from(n).ok())
            .ok_or("LLVM scalar conversion requires constant control")?;
        let width = if control == 4 {
            VectorWidth::Xmm
        } else {
            VectorWidth::Zmm
        };
        if truncate {
            Rounding::sae(width, control)
        } else {
            Rounding::new(width, control)
        }
    }

    fn gpr_from_float(
        &mut self,
        plan: &Plan,
        source: ir::ValueId,
        result: TypeId,
        rounding: Rounding,
    ) -> Result<Selected, &'static str> {
        let source = self.vector_address(source)?;
        let destination = self
            .allocate(result)?
            .ok_or("LLVM scalar float conversion has no result")?;
        let arguments = [self.pointer(source)?, self.pointer(destination)?];
        let mut draft = self.context.output.assembly()?;
        draft.bind(asm::Kind::Vector, xmm(0), true, Output::None, false)?;
        draft.binding(
            asm::Kind::Integer(plan.storage),
            Some(Gpr::Ax),
            false,
            true,
            false,
        )?;
        let assembly = plan.finish(draft, rounding, true)?;
        self.builder.asm(assembly, &arguments)?;
        self.builder
            .load(plan.storage, destination.operand)
            .map(Selected::Runtime)
    }

    fn gpr_into_float(
        &mut self,
        plan: &Plan,
        [upper, integral]: [ir::ValueId; 2],
        result: TypeId,
        rounding: Rounding,
    ) -> Result<Selected, &'static str> {
        let upper = self.vector_address(upper)?;
        let destination = self
            .allocate(result)?
            .ok_or("LLVM scalar integer conversion has no result")?;
        let arguments = [
            self.pointer(destination)?,
            self.pointer(upper)?,
            self.value(integral)?.runtime()?,
        ];
        let mut draft = self.context.output.assembly()?;
        draft.bind(asm::Kind::Vector, xmm(0), false, Output::Snapshot, false)?;
        draft.bind(asm::Kind::Vector, xmm(1), true, Output::None, false)?;
        draft.binding(
            asm::Kind::Integer(plan.storage),
            Some(Gpr::Ax),
            true,
            false,
            false,
        )?;
        let assembly = plan.finish(draft, rounding, false)?;
        self.builder.asm(assembly, &arguments)?;
        Ok(Selected::Object(destination))
    }
}

struct Plan {
    shape: (Primitive, u64),
    integer: TypeId,
    storage: Type,
    encoding: [u8; 3],
}

impl Plan {
    const fn new(operation: GprConversion) -> Self {
        let (map, pp, shape) = match operation.lane {
            FloatLane::Half => (0xf5, 2, (Primitive::F16, 8)),
            FloatLane::Single => (0xf1, 2, (Primitive::F32, 4)),
            FloatLane::Double => (0xf1, 3, (Primitive::F64, 2)),
        };
        let (integer, storage) = match (operation.unsigned, operation.wide) {
            (false, false) => (Primitive::I32, Type::I32),
            (false, true) => (Primitive::I64, Type::I64),
            (true, false) => (Primitive::U32, Type::U32),
            (true, true) => (Primitive::U64, Type::I64),
        };
        let word = if operation.wide { 0x80 } else { 0 };
        let (vvvv, opcode) = match operation.kind {
            GprConversionKind::ToInteger { truncate } => {
                let base = if operation.unsigned { 0x78 } else { 0x2c };
                (0x7c, base + if truncate { 0 } else { 1 })
            }
            GprConversionKind::FromInteger => (0x74, if operation.unsigned { 0x7b } else { 0x2a }),
        };
        Self {
            shape,
            integer: TypeId::primitive(integer),
            storage,
            encoding: [map, word | vvvv | pp, opcode],
        }
    }

    fn vector(&self, lower: &Lower<'_, '_, '_>, ty: TypeId) -> Result<bool, &'static str> {
        Ok(lower
            .context
            .aggregates
            .simd_shape(lower.context.types, ty)?
            == shape(self.shape.0, self.shape.1))
    }

    fn finish(
        &self,
        mut draft: asm::Draft<'_>,
        rounding: Rounding,
        float_input: bool,
    ) -> Result<asm::AssemblyId, &'static str> {
        let [map, mode, opcode] = self.encoding;
        draft.text(&format!(
            ".byte 0x62, {map:#04x}, {mode:#04x}, {:#04x}, {opcode:#04x}, 0xc0",
            rounding.prefix(0)
        ))?;
        rounding.finish(draft, float_input)
    }
}

const fn xmm(index: u8) -> Registers {
    Registers::Fixed(FixedRegister::Vector(index))
}
