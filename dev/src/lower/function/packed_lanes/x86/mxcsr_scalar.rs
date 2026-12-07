//! SSE scalar conversions preserve the signed result and untouched vector lanes.
use super::{FloatingLanes, Lower, Primitive, Selected, Type, TypeId, ir, mxcsr_conversion};
use crate::{lowir::asm, support::llvm_symbols::ScalarConversion};

impl Lower<'_, '_, '_> {
    pub(super) fn scalar_conversion(
        &mut self,
        conversion: ScalarConversion,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        match conversion {
            ScalarConversion::ToInteger {
                doubles,
                truncate,
                wide,
            } => {
                self.scalar_float_to_integer((doubles, truncate, wide), parameters, inputs, result)
            }
            ScalarConversion::NarrowDouble => self.narrow_scalar_double(parameters, inputs, result),
        }
    }

    fn scalar_float_to_integer(
        &mut self,
        (doubles, truncate, wide): (bool, bool, bool),
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[parameter], &[input]) = (parameters, inputs) else {
            return Err("LLVM scalar float conversion requires one checked vector");
        };
        let (primitive, storage) = if wide {
            (Primitive::I64, Type::I64)
        } else {
            (Primitive::I32, Type::I32)
        };
        if result != TypeId::primitive(primitive)
            || !self.matches_floating_lanes(scalar_lanes(doubles), parameter)?
        {
            return Err("LLVM scalar float conversion differs from its actual signature");
        }
        let source = self.vector_address(input)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM scalar float conversion lost its output storage")?;
        let arguments = [self.pointer(source)?, self.pointer(output)?];
        let mut assembly = self.context.output.assembly()?;
        assembly.bind(asm::Kind::Vector, xmm(0), true, asm::Output::None, false)?;
        assembly.binding(
            asm::Kind::Integer(storage),
            Some(asm::Gpr::Ax),
            false,
            true,
            true,
        )?;
        let prefix = if doubles { 0xf2 } else { 0xf3 };
        let opcode = if truncate { 0x2c } else { 0x2d };
        let rex = if wide { "0x48, " } else { "" };
        // ModRM C0 reads XMM0 and writes EAX or RAX according to REX.W.
        assembly.text(&format!(
            ".byte 0x{prefix:02x}, {rex}0x0f, 0x{opcode:02x}, 0xc0"
        ))?;
        self.builder.asm(mxcsr_conversion(assembly)?, &arguments)?;
        self.builder
            .load(storage, output.operand)
            .map(Selected::Runtime)
    }

    fn narrow_scalar_double(
        &mut self,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[preserved, converted], &[left, right]) = (parameters, inputs) else {
            return Err("LLVM scalar double narrowing requires two checked vectors");
        };
        if preserved != result
            || !self.matches_floating_lanes(scalar_lanes(false), preserved)?
            || !self.matches_floating_lanes(scalar_lanes(true), converted)?
        {
            return Err("LLVM scalar double narrowing differs from its actual signature");
        }
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM scalar double narrowing lost its output storage")?;
        let arguments = [
            self.pointer(left)?,
            self.pointer(output)?,
            self.pointer(right)?,
        ];
        let mut assembly = self.context.output.assembly()?;
        assembly.bind(asm::Kind::Vector, xmm(0), true, asm::Output::Snapshot, true)?;
        assembly.bind(asm::Kind::Vector, xmm(1), true, asm::Output::None, false)?;
        // Legacy CVTSD2SS writes lane zero of XMM0, leaving its other lanes intact.
        assembly.text(".byte 0xf2, 0x0f, 0x5a, 0xc1")?;
        self.builder.asm(mxcsr_conversion(assembly)?, &arguments)?;
        Ok(Selected::Object(output))
    }
}

const fn scalar_lanes(doubles: bool) -> FloatingLanes {
    FloatingLanes {
        doubles,
        scalar: true,
        wide: false,
    }
}

const fn xmm(index: u8) -> asm::Registers {
    asm::Registers::Fixed(asm::FixedRegister::Vector(index))
}
