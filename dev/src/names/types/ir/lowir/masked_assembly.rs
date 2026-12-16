use super::model::Inst;
use super::{Body, Builder, Lower, Memory, Ty, TypeId, ValueId};
use crate::assembly::{MaskedMode, MaskedMove};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;
use std::{
    fmt::{self, Display},
    io::{self, Write},
};

pub(super) struct TemplateName(pub(super) MaskedMove);

impl Display for TemplateName {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (mnemonic, mode, _) = self.0.describe();
        let suffix = match mode {
            MaskedMode::Merge => "merge",
            MaskedMode::Zero => "zero",
            MaskedMode::Store => "store",
        };
        write!(out, "@rg.asm.{mnemonic}.{suffix}")
    }
}

pub(super) fn argument_count(op: MaskedMove) -> usize {
    op.inputs() + usize::from(op.describe().1 != MaskedMode::Store)
}

pub(super) fn write_templates(mut out: impl Write, mut enabled: u16) -> io::Result<()> {
    while enabled != 0 {
        let tag = u8::try_from(enabled.trailing_zeros())
            .map_err(|_| crate::source::Missing("representable bit position"))?;
        enabled &= enabled - 1;
        write_template(
            &mut out,
            MaskedMove::from_tag(tag).ok_or(crate::source::Missing("MaskedMove template"))?,
        )?;
    }
    Ok(())
}

fn write_template(out: &mut impl Write, op: MaskedMove) -> io::Result<()> {
    use MaskedMode::{Merge, Store, Zero};
    let (mnemonic, mode, _) = op.describe();
    let name = TemplateName(op);
    let effects = if mode == Store { "write 1" } else { "read 2" };
    writeln!(
        out,
        "assembly {name} intel {effects} 0 0 {} {{",
        argument_count(op)
    )?;
    writeln!(
        out,
        "  operand ptr 0 -1 1 0 0 {{ alternative 1 0 -1 {{ group (r10:0) group (r11:0) }} }}"
    )?;
    writeln!(
        out,
        "  operand u8 1 -1 1 0 0 {{ alternative 1 0 -1 {{ group (k1:8) group (k2:8) }} }}"
    )?;
    let vector = match mode {
        Merge => "v128 2 3 3 0 0",
        Zero => "v128 -1 2 2 0 0",
        Store => "v128 2 -1 1 0 0",
    };
    writeln!(
        out,
        "  operand {vector} {{ alternative 1 0 -1 {{ group (xmm14:0) group (xmm15:0) }} }}"
    )?;
    if mode == Store {
        writeln!(
            out,
            "  text \"{mnemonic} [\"\n  use 0 0 0 0\n  text \"]{{\"\n  use 1 0 0 0"
        )?;
        writeln!(out, "  text \"}}, \"\n  use 2 0 0 0")?;
    } else {
        writeln!(
            out,
            "  text \"{mnemonic} \"\n  use 2 0 0 0\n  text \"{{\"\n  use 1 0 0 0"
        )?;
        let zero = if mode == Zero { "{z}" } else { "" };
        writeln!(out, "  text \"}}{zero}, [\"\n  use 0 0 0 0\n  text \"]\"")?;
    }
    writeln!(out, "}}")
}

impl Lower<'_> {
    pub(super) fn masked_assembly(
        &mut self,
        op: MaskedMove,
        (result, ty): (ValueId, TypeId),
        ([address, mask, vector], body): ([Option<ValueId>; 3], &Body),
        build: &mut Builder,
    ) -> LowerResult<()> {
        let address = self.values[address.ok_or(Missing("assembly address operand"))?.index()]
            .ok_or(Missing("scalar operand"))?;
        let mask = mask.ok_or(Missing("mask register input"))?;
        let mask_ty = self.source.model.value(body, mask).ty;
        let mask = self.values[mask.index()].ok_or(Missing("scalar operand"))?;
        let mask = if self.ty(mask_ty).0 == Ty::U8 {
            mask
        } else {
            build.copy(Ty::U8, mask)
        };
        let input = vector.map(|input| build.load(Ty::V128, self.objects[&input]));
        let output = self
            .layouts
            .get(ty)
            .filter(|layout| layout.size != 0)
            .map(|layout| {
                let slot = build.object(layout.size, layout.align());
                self.objects.insert(result, slot);
                build.memory_address(Memory::Slot(slot))
            });
        let first = build.assembly_arguments(
            [Some(address), Some(mask), input, output]
                .into_iter()
                .flatten(),
        )?;
        build.body.insts.push(Inst::AssemblyMasked(op, first));
        self.program.masked_assembly |= 1 << op.tag();
        Ok(())
    }
}
