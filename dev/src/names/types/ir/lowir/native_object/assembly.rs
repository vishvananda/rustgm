use std::io;

use super::super::inline_assembly::{Assembly, Carrier};
use super::super::model::Ty;
use super::{Unit, abi, object_type, scalar};
use crate::assembly::{
    ASM_ATT, ASM_NOMEM, ASM_NOSTACK, ASM_PRESERVES_FLAGS, ASM_PURE, ASM_READONLY, AssemblyRegister,
    ExplicitRegister, MemoryAssembly,
    template::{Constraint, Modifier, OperandClass, Piece},
};

impl Unit<'_> {
    pub(super) fn assembly(&mut self, index: u32) -> io::Result<u32> {
        if let Some(&id) = self.assemblies.get(&index) {
            return Ok(id);
        }
        let source = &self.program.inline_assembly[index as usize];
        let mut packet = inline_template(source)?;
        if (index as usize) < self.program.global_assembly_count {
            packet.properties = 1;
            packet.state_read = 0;
            packet.state_write = 0;
        }
        let id = self.context.assembly(&packet)?;
        self.assemblies.insert(index, id);
        Ok(id)
    }

    pub(super) fn black_box(&mut self) -> io::Result<u32> {
        if let Some(id) = self.black_box {
            return Ok(id);
        }
        let mut packet = abi::Assembly {
            dialect: 1,
            memory: 3,
            properties: 1,
            arguments: 1,
            ..abi::Assembly::default()
        };
        packet.operand(
            scalar(Ty::Ptr),
            0,
            abi::NO_ID,
            1,
            false,
            Some((1, false, registers(AssemblyRegister::General))),
        )?;
        let id = self.context.assembly(&packet)?;
        self.black_box = Some(id);
        Ok(id)
    }

    /// Zero-byte assembly barrier that keeps the caller's stack frame live
    /// across tail-position calls when the frame has over-aligned (>16-byte)
    /// object slots, preventing CPPGM's -O3 sibling tail-call pass from
    /// freeing a dynamically realigned slot before the callee reads it.
    pub(super) fn frame_fence(&mut self) -> io::Result<u32> {
        if let Some(id) = self.frame_fence {
            return Ok(id);
        }
        let packet = abi::Assembly {
            dialect: 1,
            memory: 0,
            properties: 1,
            state_read: 24,
            state_write: 0,
            arguments: 0,
            ..abi::Assembly::default()
        };
        let id = self.context.assembly(&packet)?;
        self.frame_fence = Some(id);
        Ok(id)
    }

    pub(super) fn memory_assembly(&mut self, operation: MemoryAssembly) -> io::Result<u32> {
        use super::super::memory_assembly::{
            argument_count, instruction_text, memory_effects, operands,
        };
        let tag = operation.tag();
        if let Some(&id) = self.memory_assemblies.get(&tag) {
            return Ok(id);
        }
        let (memory, state_read, state_write) = memory_effects(operation.instruction());
        let mut packet = abi::Assembly {
            dialect: 1,
            memory,
            properties: 1,
            state_read,
            state_write,
            arguments: crate::source::output_index(argument_count(operation))?,
            text: instruction_text(operation.instruction()),
            ..abi::Assembly::default()
        };
        packet.pieces.push(abi::piece_text(
            0,
            crate::source::output_index(packet.text.len())?,
        ));
        for (index, (ty, register, access, output)) in operands(operation)?.enumerate() {
            let register = abi::register(0, register, 0, 0);
            packet.operand(
                scalar(ty),
                crate::source::output_index(index)?,
                output.unwrap_or(abi::NO_ID),
                access,
                false,
                Some((1, false, vec![register])),
            )?;
        }
        let id = self.context.assembly(&packet)?;
        self.memory_assemblies.insert(tag, id);
        Ok(id)
    }
}

fn inline_template(assembly: &Assembly) -> io::Result<abi::Assembly<'_>> {
    let template = &assembly.template;
    let options = template.options;
    let mut result = abi::Assembly {
        dialect: u8::from(options & ASM_ATT == 0),
        memory: match options & (ASM_NOMEM | ASM_READONLY) {
            ASM_NOMEM => 0,
            ASM_READONLY => 1,
            _ => 3,
        },
        properties: (if options & ASM_PURE != 0 { 2 } else { 1 })
            | (if options & ASM_NOSTACK == 0 { 12 } else { 0 })
            | (if template.may_unwind() { 16 } else { 0 })
            | (if template.diverges() { 32 } else { 0 }),
        state_read: 24,
        state_write: if options & ASM_PRESERVES_FLAGS == 0 {
            7
        } else {
            0
        },
        arguments: abi::count(assembly.arguments().len())?,
        text: &template.text,
        ..abi::Assembly::default()
    };
    let mut argument = 0;
    let mut indices = [0; crate::assembly::template::MAX_OPERANDS];
    let mut next_operand = 0;
    for (index, (&constraint, &carrier)) in
        template.operands.iter().zip(&assembly.carriers).enumerate()
    {
        if constraint
            .class
            .explicit()
            .and_then(ExplicitRegister::clobber_bank)
            .is_some()
        {
            continue;
        }
        indices[index] = next_operand;
        next_operand += 1;
        operand(&mut result, constraint, carrier, &mut argument)?;
    }
    if template.labels != 0 {
        result.operand(scalar(Ty::I32), abi::NO_ID, argument, 66, false, None)?;
    }
    clobbers(assembly, &mut result)?;
    for &piece in &template.pieces {
        result.pieces.push(match piece {
            Piece::Text(start, end) => abi::piece_text(start, end),
            Piece::Operand(index, modifier) => {
                let index = usize::from(index);
                let class = template.operands[index].class;
                let (width, offset) = modifier_bits(modifier, class, assembly.carriers[index].ty);
                let format = match class {
                    OperandClass::Register(_) => 0,
                    OperandClass::Constant | OperandClass::Symbol => 1,
                    OperandClass::Label => 3,
                };
                abi::piece_operand(indices[index], format, width, offset)
            }
        });
    }
    Ok(result)
}

fn next_argument(index: &mut u32, present: bool) -> u32 {
    if !present {
        return abi::NO_ID;
    }
    let result = *index;
    *index += 1;
    result
}

fn operand(
    assembly: &mut abi::Assembly<'_>,
    constraint: Constraint,
    carrier: Carrier,
    index: &mut u32,
) -> io::Result<()> {
    let read = constraint.input || constraint.class == OperandClass::Label;
    let input = next_argument(index, read);
    let output = next_argument(index, constraint.output && !constraint.discard);
    let flags = u8::from(read) | (u8::from(constraint.output) << 1);
    let ty = if carrier.ty == Ty::Object {
        let storage = carrier
            .storage
            .ok_or(crate::source::Missing("assembly operand storage"))?;
        object_type(storage.size, storage.align())
    } else {
        scalar(carrier.ty)
    };
    let alternative = match constraint.class {
        OperandClass::Register(register) => (
            1,
            constraint.output && !constraint.late,
            registers(register),
        ),
        OperandClass::Constant => (4, false, Vec::new()),
        OperandClass::Symbol => (8, false, Vec::new()),
        OperandClass::Label => (16, false, Vec::new()),
    };
    assembly.operand(
        ty,
        input,
        output,
        flags,
        constraint.input && carrier.storage.is_some(),
        Some(alternative),
    )
}

fn registers(register: AssemblyRegister) -> Vec<abi::Register> {
    use AssemblyRegister::{Abcd, Byte, General, Mask, Xmm, Ymm, Zmm};
    if let Some(fixed) = register.explicit() {
        let number = fixed.number();
        let (bank, bits, offset) = match fixed.class() {
            Byte if fixed.is_high_byte() => (0, 8, 0),
            General | Byte => (0, 0, 0),
            Xmm | Ymm | Zmm => (1, 0, 0),
            Mask => (2, 0, 0),
            _ => unreachable!("clobber-only register has no value constraint"),
        };
        return vec![abi::register(bank, number, bits, offset)];
    }
    let (bank, first, end) = match register {
        Abcd => (0, 0, 3),
        General | Byte => (0, 0, 16),
        Xmm | Ymm => (1, 0, 16),
        Zmm => (1, 0, 32),
        Mask => (2, 1, 8),
        _ => unreachable!(),
    };
    (first..end)
        .filter(|number| bank != 0 || !matches!(number, 3..=5))
        .map(|number| abi::register(bank, number, 0, 0))
        .collect()
}

fn clobbers(source: &Assembly, assembly: &mut abi::Assembly<'_>) -> io::Result<()> {
    let template = &source.template;
    let outputs = template
        .operands
        .iter()
        .filter(|operand| operand.output)
        .filter_map(|operand| operand.class.explicit());
    if template.clobber_abis.is_empty() {
        for register in outputs {
            add_clobber(assembly, register);
        }
    } else {
        let written = outputs.fold(0, |bits, register| bits | register.overlap_bit());
        for register in ExplicitRegister::call_clobbers(template.clobber_abis.includes_sysv()) {
            if register.clobber_bank().is_some() {
                add_clobber(assembly, register);
            } else if written & register.overlap_bit() == 0 {
                let ty = match register.class() {
                    AssemblyRegister::Xmm => Ty::V128,
                    AssemblyRegister::Mask => Ty::U16,
                    _ => Ty::I64,
                };
                let constraint = Constraint {
                    class: OperandClass::Register(AssemblyRegister::Explicit(register)),
                    input: false,
                    output: true,
                    late: true,
                    discard: true,
                };
                operand(assembly, constraint, Carrier { ty, storage: None }, &mut 0)?;
            }
        }
    }
    Ok(())
}

fn add_clobber(assembly: &mut abi::Assembly<'_>, register: ExplicitRegister) {
    if let Some(bank) = register.clobber_bank() {
        let (bank, bits) = match bank {
            "st" => (3, 80),
            "mm" => (4, 64),
            "tmm" => (5, 0),
            _ => unreachable!(),
        };
        assembly
            .clobbers
            .push(abi::register(bank, register.number(), bits, 0));
    }
}

fn modifier_bits(modifier: Modifier, class: OperandClass, ty: Ty) -> (u16, u8) {
    match modifier {
        Modifier::Default
            if matches!(
                class,
                OperandClass::Register(AssemblyRegister::General | AssemblyRegister::Abcd)
            ) && ty.width() < 64 =>
        {
            (64, 0)
        }
        Modifier::Default => (0, 0),
        Modifier::Byte => (8, 0),
        Modifier::HighByte => (8, 8),
        Modifier::Word => (16, 0),
        Modifier::Dword => (32, 0),
        Modifier::Qword => (64, 0),
        Modifier::Xmm => (128, 0),
        Modifier::Ymm => (256, 0),
        Modifier::Zmm => (512, 0),
    }
}
