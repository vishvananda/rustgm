//! Packed float conversions read the floating-point environment in one instruction.
use super::{FloatingLanes, Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::lowir::asm;

impl Lower<'_, '_, '_> {
    pub(super) fn packed_float_to_integer(
        &mut self,
        lanes: FloatingLanes,
        truncate: bool,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[parameter], &[input]) = (parameters, inputs) else {
            return Err("LLVM packed float conversion requires one checked vector");
        };
        let count = if lanes.wide && !lanes.doubles { 8 } else { 4 };
        let expected = SimdShape::Ready {
            lane: TypeId::primitive(Primitive::I32),
            count,
        };
        if !self.matches_floating_lanes(lanes, parameter)?
            || self
                .context
                .aggregates
                .simd_shape(self.context.types, result)?
                != expected
        {
            return Err("LLVM packed float conversion differs from its actual signature");
        }
        let source = self.vector_address(input)?;
        let destination = self
            .allocate(result)?
            .ok_or("LLVM packed float conversion lost its result storage")?;
        let operands = [self.pointer(source)?, self.pointer(destination)?];
        let mut assembly = self.context.output.assembly()?;
        assembly.bind(
            registers(lanes.wide),
            asm::Registers::Fixed(asm::FixedRegister::Vector(0)),
            true,
            asm::Output::None,
            false,
        )?;
        assembly.bind(
            registers(count == 8),
            asm::Registers::Fixed(asm::FixedRegister::Vector(1)),
            false,
            asm::Output::Snapshot,
            true,
        )?;
        let (legacy, vex, opcode) = match (lanes.doubles, truncate) {
            (false, false) => (0x66, 0xFD, 0x5B),
            (false, true) => (0xF3, 0xFE, 0x5B),
            (true, false) => (0xF2, 0xFF, 0xE6),
            (true, true) => (0x66, 0xFD, 0xE6),
        };
        // ModRM C8 selects register 1 as the result and register 0 as the input.
        // The effectful assembly preserves MXCSR ordering and one exception point.
        let (first, second) = if lanes.wide {
            (0xC5, vex)
        } else {
            (legacy, 0x0F)
        };
        assembly.text(&format!(
            ".byte 0x{first:02x}, 0x{second:02x}, 0x{opcode:02x}, 0xc8"
        ))?;
        let assembly = assembly.finish_memory(
            asm::SIDE_EFFECT,
            asm::MXCSR_CONTROL,
            asm::MXCSR_STATUS,
            false,
            asm::Memory::None,
        )?;
        self.builder.asm(assembly, &operands)?;
        Ok(Selected::Object(destination))
    }
}

const fn registers(wide: bool) -> asm::Kind {
    if wide {
        asm::Kind::WideVector(asm::Wide::Ymm)
    } else {
        asm::Kind::Vector
    }
}
