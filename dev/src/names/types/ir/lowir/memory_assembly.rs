use super::model::Inst;
use super::{Address, Builder, Cast, Lower, Operand, Ty, TypeId, ValueId};
use crate::assembly::{MemoryAssembly, MemoryInstruction, MemoryOperand};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;
use crate::source::output_index;
use std::{
    fmt,
    io::{self, Write},
};

pub(super) struct TemplateName(pub(super) MemoryAssembly);

impl fmt::Display for TemplateName {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}.{}", self.0.instruction().name(), self.0.retained())
    }
}

pub(super) fn argument_count(op: MemoryAssembly) -> usize {
    op.operands().len() + op.outputs()
}

pub(super) fn memory_effects(instruction: MemoryInstruction) -> (u8, u32, u32) {
    use MemoryInstruction::{MoveBackward, MoveBytes, MoveWords, StoreBytes, StoreWords};
    match instruction {
        StoreBytes | StoreWords => (2, 32, 0),
        MoveBackward => (3, 0, 1),
        MoveBytes | MoveWords => (3, 32, 0),
    }
}

pub(super) fn operands(
    op: MemoryAssembly,
) -> io::Result<impl Iterator<Item = (Ty, u8, u8, Option<u32>)>> {
    let mut output = crate::source::output_index(op.operands().len())?;
    Ok(op.operands().iter().enumerate().map(move |(input, role)| {
        let (ty, register, access) = match role {
            MemoryOperand::Count => (Ty::I64, 1, 3),
            MemoryOperand::Destination => (Ty::Ptr, 7, 3),
            MemoryOperand::Source => (Ty::Ptr, 6, 3),
            MemoryOperand::Fill => (Ty::I64, 0, 1),
            MemoryOperand::LeadingCount => (Ty::I32, 10, 1),
            MemoryOperand::WordCount => (Ty::I64, 11, 1),
        };
        let destination = (matches!(role, MemoryOperand::Destination | MemoryOperand::Source)
            && op.retained() & (1 << (input - 1)) != 0)
            .then(|| {
                let destination = output;
                output += 1;
                destination
            });
        (ty, register, access, destination)
    }))
}

pub(super) fn instruction_text(instruction: MemoryInstruction) -> &'static str {
    use MemoryInstruction::{MoveBackward, MoveBytes, MoveWords, StoreBytes, StoreWords};
    match instruction {
        MoveBytes => "rep movsb",
        MoveWords => "rep movsq",
        StoreBytes => "rep stosb",
        StoreWords => "rep stosq",
        MoveBackward => {
            "std\nrep movsb\nsub rsi, 7\nsub rdi, 7\nmov rcx, r11\nrep movsq\nadd rsi, 7\nadd rdi, 7\nmov ecx, r10d\nrep movsb\ncld"
        }
    }
}

pub(super) fn write_templates(mut out: impl Write, mut enabled: u32) -> io::Result<()> {
    while enabled != 0 {
        let tag = u8::try_from(enabled.trailing_zeros())
            .map_err(|_| crate::source::Missing("representable bit position"))?;
        enabled &= enabled - 1;
        let op = MemoryAssembly::from_tag(tag)
            .ok_or(crate::source::Missing("MemoryAssembly template"))?;
        let (effect, read, write) = memory_effects(op.instruction());
        let effect = if effect == 2 { "write" } else { "readwrite" };
        writeln!(
            out,
            "assembly {} intel {effect} 1 {read} {write} {} {{",
            TemplateName(op),
            argument_count(op)
        )?;
        for (input, (ty, register, access, output)) in operands(op)?.enumerate() {
            let destination = output.map_or(-1, i64::from);
            let register = super::inline_assembly::GPRS[usize::from(register)];
            writeln!(
                out,
                "  operand {ty} {input} {destination} {access} 0 0 {{ alternative 1 0 -1 {{ group ({register}:0) }} }}"
            )?;
        }
        write!(out, "  text \"")?;
        super::inline_assembly::write_assembly_text(&mut out, instruction_text(op.instruction()))?;
        writeln!(out, "\"\n}}")?;
    }
    Ok(())
}

impl Lower<'_> {
    pub(super) fn memory_assembly(
        &mut self,
        op: MemoryAssembly,
        (id, ty): (ValueId, TypeId),
        inputs: impl Iterator<Item = (Operand, Ty)>,
        build: &mut Builder,
    ) -> LowerResult<()> {
        let mut arguments = [None; 5];
        let input_count = op.operands().len();
        for (slot, ((operand, actual), role)) in arguments.iter_mut().zip(inputs.zip(op.operands()))
        {
            let expected = match role {
                MemoryOperand::Destination | MemoryOperand::Source => Ty::Ptr,
                MemoryOperand::LeadingCount => Ty::I32,
                _ => Ty::I64,
            };
            *slot = Some(if expected == actual {
                operand
            } else {
                build.scalar_cast(
                    Cast::IntegerToInteger,
                    (expected, false),
                    (actual, false),
                    operand,
                )
            });
        }
        if op.outputs() != 0 {
            let layout = self.layouts.get(ty).ok_or(Missing("native type layout"))?;
            let slot = build.object(layout.size, layout.align());
            self.objects.insert(id, slot);
            let tuple = Address::slot(slot, layout.align());
            for (index, argument) in arguments[input_count..]
                .iter_mut()
                .take(op.outputs())
                .enumerate()
            {
                let pointer =
                    tuple.offset(build, self.layouts.tuple_offset(ty, output_index(index)?));
                *argument = Some(build.memory_address(pointer.memory));
            }
        }
        let first = build.assembly_arguments(arguments.into_iter().flatten())?;
        build.body.insts.push(Inst::AssemblyMemory(op, first));
        self.program.memory_assembly |= 1 << op.tag();
        Ok(())
    }
}
