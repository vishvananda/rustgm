use super::model::Inst;
use super::{Builder, Lower, Memory, Operand, Ty};
use crate::assembly::FloatAssembly;
use crate::names::types::ir::lowir::LowerResult;
use crate::numeric::FloatType;
use std::{
    fmt,
    io::{self, Write},
};

pub(super) struct TemplateName(pub(super) FloatAssembly);

impl fmt::Display for TemplateName {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "@rg.asm.{}", self.0.name())
    }
}

pub(super) fn scalar(op: FloatAssembly) -> Ty {
    if op.float() == FloatType::F32 {
        Ty::F32
    } else {
        Ty::F64
    }
}

pub(super) fn write_templates(mut out: impl Write, mut enabled: u8) -> io::Result<()> {
    while enabled != 0 {
        let tag = u8::try_from(enabled.trailing_zeros())
            .map_err(|_| crate::source::Missing("representable bit position"))?;
        let op =
            FloatAssembly::from_tag(tag).ok_or(crate::source::Missing("FloatAssembly template"))?;
        enabled &= enabled - 1;
        let ty = scalar(op);
        let inputs = op.inputs();
        writeln!(
            out,
            "assembly {} intel none 2 16 4 {} {{",
            TemplateName(op),
            inputs + 1
        )?;
        writeln!(
            out,
            "  operand {ty} 0 {inputs} 3 0 0 {{ alternative 1 0 -1 {{ group (xmm14:0) }} }}"
        )?;
        if inputs == 3 {
            writeln!(
                out,
                "  operand {ty} 1 -1 1 0 0 {{ alternative 1 0 -1 {{ group (xmm15:0) }} }}"
            )?;
            writeln!(
                out,
                "  operand {ty} 2 -1 1 0 0 {{ alternative 1 0 -1 {{ group (xmm13:0) }} }}"
            )?;
        }
        let registers = if inputs == 1 {
            "xmm14, xmm14"
        } else if op.fma4() {
            "xmm14, xmm14, xmm15, xmm13"
        } else {
            "xmm14, xmm15, xmm13"
        };
        writeln!(out, "  text \"{} {registers}\"\n}}", op.name())?;
    }
    Ok(())
}

impl Lower<'_> {
    pub(super) fn float_assembly(
        &mut self,
        op: FloatAssembly,
        inputs: [Option<Operand>; 3],
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        let ty = scalar(op);
        let slot = build.slot(ty);
        let output = build.memory_address(Memory::Slot(slot));
        let first = build.assembly_arguments(inputs.into_iter().flatten().chain([output]))?;
        build.body.insts.push(Inst::AssemblyFloat(op, first));
        self.program.float_assembly |= 1 << op.tag();
        Ok(build.load(ty, slot))
    }
}
