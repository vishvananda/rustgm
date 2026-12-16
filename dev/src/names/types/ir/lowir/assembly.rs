use super::model::{Binary, Cmp, Inst};
use super::{Builder, Lower, Memory, Operand, Ty, TypeId, ValueId};
use super::{Missing, Result};
use crate::assembly::{AssemblyRegister, OperandKind, StreamingMove};
use std::{
    fmt::{self, Display},
    io::{self, Write},
};

pub(super) struct TemplateName(pub(super) StreamingMove);

impl Display for TemplateName {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        use OperandKind::{Int32, Int64, Vector32, Vector64};
        let op = self.0.describe();
        let suffix = match op.operand {
            Int32 => "32",
            Int64 => "64",
            Vector32 => "256",
            Vector64 => "512",
            _ => "",
        };
        write!(out, "@rg.asm.{}{suffix}", op.mnemonic)
    }
}

pub(super) fn operand_type(kind: OperandKind) -> Ty {
    use OperandKind::{Float32, Float64, Int32, Int64, Vector16, Vector32, Vector64};
    match kind {
        Int32 => Ty::I32,
        Int64 => Ty::I64,
        Float32 => Ty::F32,
        Float64 => Ty::F64,
        Vector16 => Ty::V128,
        Vector32 | Vector64 => Ty::Object,
    }
}

pub(super) fn write_templates(mut out: impl Write, mut enabled: u32) -> io::Result<()> {
    while enabled != 0 {
        let tag = u8::try_from(enabled.trailing_zeros())
            .map_err(|_| crate::source::Missing("representable bit position"))?;
        enabled &= enabled - 1;
        let movement =
            StreamingMove::from_tag(tag).ok_or(crate::source::Missing("StreamingMove template"))?;
        write_template(&mut out, movement)?;
    }
    Ok(())
}

fn write_template(out: &mut impl Write, movement: StreamingMove) -> io::Result<()> {
    let op = movement.describe();
    let value = operand_type(op.operand);
    let (low, high) = match op.operand.register() {
        AssemblyRegister::General => ("r8", "r9"),
        AssemblyRegister::Abcd
        | AssemblyRegister::Byte
        | AssemblyRegister::Mask
        | AssemblyRegister::Eax
        | AssemblyRegister::Ecx
        | AssemblyRegister::Edx
        | AssemblyRegister::Rax
        | AssemblyRegister::Rdx
        | AssemblyRegister::Rcx
        | AssemblyRegister::Rdi
        | AssemblyRegister::Rsi
        | AssemblyRegister::Al
        | AssemblyRegister::Explicit(_) => unreachable!(),
        AssemblyRegister::Xmm => ("xmm14", "xmm15"),
        AssemblyRegister::Ymm => ("ymm14", "ymm15"),
        AssemblyRegister::Zmm => ("zmm14", "zmm15"),
    };
    let (effect, flags, source, target, access) = if op.load {
        ("read", if op.pure { 2 } else { 1 }, -1, 1, 2)
    } else {
        ("write", 1, 1, -1, 1)
    };
    writeln!(
        out,
        "assembly {} intel {effect} {flags} 0 0 2 {{",
        TemplateName(movement)
    )?;
    writeln!(out, "  operand ptr 0 -1 1 0 0 {{")?;
    writeln!(
        out,
        "    alternative 1 0 -1 {{ group (r10:0) group (r11:0) }}"
    )?;
    writeln!(out, "  }}")?;
    if value == Ty::Object {
        let storage_input = u8::from(!op.load);
        writeln!(
            out,
            "  operand obj<{}x1> {source} {target} {access} {storage_input} 0 {{",
            op.operand.bytes()
        )?;
    } else {
        writeln!(out, "  operand {value} {source} {target} {access} 0 0 {{")?;
    }
    let early = u8::from(op.load);
    writeln!(
        out,
        "    alternative 1 {early} -1 {{ group ({low}:0) group ({high}:0) }}"
    )?;
    writeln!(out, "  }}")?;
    if op.load {
        writeln!(
            out,
            "  text \"{} \"\n  use 1 0 0 0\n  text \", [\"\n  use 0 0 0 0\n  text \"]\"",
            op.mnemonic
        )?;
    } else {
        writeln!(
            out,
            "  text \"{} [\"\n  use 0 0 0 0\n  text \"], \"\n  use 1 0 0 0",
            op.mnemonic
        )?;
    }
    writeln!(out, "}}")
}

impl Lower<'_> {
    pub(super) fn streaming_store(
        &mut self,
        op: StreamingMove,
        address: ValueId,
        (value, ty): (ValueId, TypeId),
        build: &mut Builder,
    ) -> Result<()> {
        let kind = op.describe().operand;
        let address = self.operand(address)?;
        let input = operand_type(kind);
        let value = match input {
            Ty::Object => build.memory_address(Memory::Slot(self.objects[&value])),
            Ty::V128 => build.load(Ty::V128, self.objects[&value]),
            Ty::F32 | Ty::F64 if self.ty(ty).0 != input => {
                // The instruction reads the low bits of the XMM operand.
                build.load(input, self.objects[&value])
            }
            _ => {
                let value = self.operand(value)?;
                if self.ty(ty).0 == input {
                    value
                } else {
                    build.copy(input, value)
                }
            }
        };
        self.streaming_move(op, address, value, build);

        Ok(())
    }

    pub(super) fn streaming_load(
        &mut self,
        op: StreamingMove,
        address: ValueId,
        (result, ty): (ValueId, TypeId),
        build: &mut Builder,
    ) -> Result<()> {
        let address = self.operand(address)?;
        let layout = self
            .object_layout(ty)
            .ok_or(Missing("result object layout"))?;
        let slot = build.object(layout.size, layout.align());
        let target = build.memory_address(Memory::Slot(slot));
        self.streaming_move(op, address, target, build);
        self.objects.insert(result, slot);

        Ok(())
    }

    fn streaming_move(
        &mut self,
        op: StreamingMove,
        address: Operand,
        value: Operand,
        build: &mut Builder,
    ) {
        let alignment = op.describe().operand.bytes();
        if alignment >= 16 {
            let bits = build.copy(Ty::I64, address);
            let mask = build.int(u128::from(alignment - 1));
            let residue = build.binary(Binary::And, Ty::I64, bits, mask);
            let zero = build.int(0);
            let misaligned = build.cmp(Cmp::Ne, Ty::I64, residue, zero);
            build.guard(misaligned);
        }
        self.program.streaming_assembly |= 1 << op.tag();
        build
            .body
            .insts
            .push(Inst::StreamingMove(op, address, value));
    }
}
