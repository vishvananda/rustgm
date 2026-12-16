use super::model::{Binary, Convert, Inst};
use super::{
    Address, Builder, End, Lower, Memory, Operand, Procedure, Symbol, Ty, TypeId, ValueId,
};
use crate::assembly::{BitAction, ScalarAssembly};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;
use crate::source::output_index;
use std::io::{self, Write};

const CPUID: u16 = 1 << 10;
const BREAKPOINT: u16 = 1 << 11;
const PAUSE: u16 = 1 << 12;
const DIVIDE_WIDE: u16 = 1 << 13;
const XGETBV: u16 = 1 << 14;

pub(super) fn write_templates(mut out: impl Write, mut enabled: u16) -> io::Result<()> {
    if enabled & PAUSE != 0 {
        enabled &= !PAUSE;
        out.write_all(b"assembly @rg.asm.pause intel none 1 0 0 0 {\n  text \"pause\"\n}\n")?;
    }
    if enabled & XGETBV != 0 {
        enabled &= !XGETBV;
        out.write_all(
            br#"assembly @rg.asm.xgetbv intel none 1 0 0 3 {
  operand i32 0 -1 1 0 0 { alternative 1 0 -1 { group (rcx:0) } }
  operand i32 -1 1 2 0 0 { alternative 1 0 -1 { group (rax:0) } }
  operand i32 -1 2 2 0 0 { alternative 1 0 -1 { group (rdx:0) } }
  text "xgetbv"
}
"#,
        )?;
    }
    if enabled & BREAKPOINT != 0 {
        enabled &= !BREAKPOINT;
        out.write_all(b"assembly @rg.asm.breakpoint intel none 1 0 0 0 {\n  text \"int3\"\n}\n")?;
    }
    if enabled & CPUID != 0 {
        enabled &= !CPUID;
        out.write_all(
            br#"assembly @rg.asm.cpuid intel readwrite 1 0 0 6 {
  operand i32 -1 3 2 0 0 { alternative 1 1 -1 { group (r10:0) } }
  operand i32 0 2 3 0 0 { alternative 1 0 -1 { group (rax:0) } }
  operand i32 1 4 3 0 0 { alternative 1 0 -1 { group (rcx:0) } }
  operand i32 -1 5 2 0 0 { alternative 1 1 -1 { group (rdx:0) } }
  text "mov "
  use 0 0 64 0
  text ", rbx\ncpuid\nxchg "
  use 0 0 64 0
  text ", rbx"
}
"#,
        )?;
    }
    if enabled & DIVIDE_WIDE != 0 {
        enabled &= !DIVIDE_WIDE;
        out.write_all(
            br#"assembly @rg.asm.divwide intel none 0 0 1 5 {
  operand i64 0 -1 1 0 0 { alternative 1 0 -1 { group (r10:0) group (r11:0) } }
  operand i64 1 3 3 0 0 { alternative 1 0 -1 { group (rax:0) } }
  operand i64 2 4 3 0 0 { alternative 1 0 -1 { group (rdx:0) } }
  text "div "
  use 0 0 0 0
}
"#,
        )?;
    }
    while enabled != 0 {
        let tag = u8::try_from(enabled.trailing_zeros())
            .map_err(|_| crate::source::Missing("representable bit position"))?;
        enabled &= enabled - 1;
        let operation = ScalarAssembly::from_tag(tag)
            .ok_or(crate::source::Missing("ScalarAssembly template"))?;
        match operation {
            ScalarAssembly::ReadFlags => out.write_all(
                b"assembly @rg.asm.readflags att none 13 33 0 1 {\n\
                  operand i64 -1 0 2 0 0 { alternative 1 0 -1 { group (r10:0) } }\n\
                  text \"pushfq\\npopq \"\n  use 0 0 0 0\n}\n",
            )?,
            ScalarAssembly::WriteFlags => out.write_all(
                b"assembly @rg.asm.writeflags att none 13 0 33 1 {\n\
                  operand i64 0 -1 1 0 0 { alternative 1 0 -1 { group (r10:0) } }\n\
                  text \"pushq \"\n  use 0 0 0 0\n  text \"\\npopfq\"\n}\n",
            )?,
            ScalarAssembly::Bit(action, wide) => {
                let effect = if action == BitAction::Test {
                    "read 2"
                } else {
                    "readwrite 1"
                };
                let index = if wide { Ty::I64 } else { Ty::I32 };
                let mnemonic = operation.mnemonic();
                writeln!(out, "assembly @rg.asm.{mnemonic} att {effect} 0 1 3 {{")?;
                writeln!(
                    out,
                    "  operand ptr 0 -1 1 0 0 {{ alternative 1 0 -1 {{ group (r10:0) }} }}"
                )?;
                writeln!(
                    out,
                    "  operand {index} 1 -1 1 0 0 {{ alternative 1 0 -1 {{ group (r11:0) }} }}"
                )?;
                writeln!(
                    out,
                    "  operand u8 -1 2 2 0 0 {{ alternative 1 1 -1 {{ group (r8:0) }} }}"
                )?;
                writeln!(
                    out,
                    "  text \"{mnemonic} \"\n  use 1 0 0 0\n  text \", (\"\n  use 0 0 0 0\n  text \")\\nsetc \"\n  use 2 0 0 0\n}}"
                )?;
            }
            ScalarAssembly::RegisterBarrier { .. } => unreachable!(),
        }
    }
    Ok(())
}

impl Lower<'_> {
    pub(super) fn pause(&mut self, build: &mut Builder) {
        self.program.scalar_assembly |= PAUSE;
        build.body.insts.push(Inst::AssemblyPause);
    }

    pub(super) fn pause_procedure(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
    ) -> LowerResult<Procedure> {
        let signature = self.signature(signature)?;
        let mut build = Builder::new(1);
        self.pause(&mut build);
        build.end(End::Return(None));
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }

    pub(super) fn xgetbv_procedure(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
    ) -> LowerResult<Procedure> {
        let signature = self.signature(signature)?;
        let mut build = Builder::new(1);
        let register = build.copy(Ty::I32, Operand::parameter(0));
        let slots = [build.slot(Ty::I32), build.slot(Ty::I32)];
        let outputs = slots.map(|slot| build.memory_address(Memory::Slot(slot)));
        let first = build.assembly_arguments(std::iter::once(register).chain(outputs))?;
        build.body.insts.push(Inst::AssemblyXgetbv(first));
        self.program.scalar_assembly |= XGETBV;
        let [low, high] = slots.map(|slot| {
            let word = build.load(Ty::I32, slot);
            build.convert(Convert::ZExt, Ty::I64, Ty::I32, word)
        });
        let shift = build.int(32);
        let high = build.binary(Binary::Shl, Ty::I64, high, shift);
        let result = build.binary(Binary::Or, Ty::I64, high, low);
        build.end(End::Return(Some(result)));
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }

    pub(super) fn breakpoint(&mut self, build: &mut Builder) {
        self.program.scalar_assembly |= BREAKPOINT;
        build.body.insts.push(Inst::AssemblyBreakpoint);
    }

    pub(super) fn cpuid(
        &mut self,
        (id, ty): (ValueId, TypeId),
        inputs: [(Operand, Ty); 2],
        build: &mut Builder,
    ) -> LowerResult<()> {
        let inputs = inputs.map(|(operand, ty)| {
            if ty == Ty::I32 {
                operand
            } else {
                build.copy(Ty::I32, operand)
            }
        });
        let outputs = self.assembly_packet::<4>((id, ty), build)?;
        let first = build.assembly_arguments(inputs.into_iter().chain(outputs))?;
        build.body.insts.push(Inst::AssemblyCpuId(first));
        self.program.scalar_assembly |= CPUID;
        Ok(())
    }

    pub(super) fn divide_wide(
        &mut self,
        result: (ValueId, TypeId),
        inputs: [(Operand, Ty); 3],
        build: &mut Builder,
    ) -> LowerResult<()> {
        let inputs = inputs.map(|(operand, ty)| {
            if ty == Ty::I64 {
                operand
            } else {
                build.copy(Ty::I64, operand)
            }
        });
        let outputs = self.assembly_packet::<2>(result, build)?;
        let first = build.assembly_arguments(inputs.into_iter().chain(outputs))?;
        build.body.insts.push(Inst::AssemblyDivideWide(first));
        self.program.scalar_assembly |= DIVIDE_WIDE;
        Ok(())
    }

    fn assembly_packet<const N: usize>(
        &mut self,
        (id, ty): (ValueId, TypeId),
        build: &mut Builder,
    ) -> LowerResult<[Operand; N]> {
        let layout = self.layouts.get(ty).ok_or(Missing("native type layout"))?;
        let slot = build.object(layout.size, layout.align());
        let tuple = Address::slot(slot, layout.align());
        self.objects.insert(id, slot);
        let mut outputs = [Operand::slot(slot); N];
        for (index, operand) in outputs.iter_mut().enumerate() {
            let output = tuple.offset(build, self.layouts.tuple_offset(ty, output_index(index)?));
            *operand = build.memory_address(output.memory);
        }
        Ok(outputs)
    }

    pub(super) fn register_barrier(
        &mut self,
        (result, ty): (ValueId, TypeId),
        inputs: [Option<(Operand, Ty)>; 2],
        build: &mut Builder,
    ) -> LowerResult<()> {
        let layout = self.layouts.get(ty).ok_or(Missing("native type layout"))?;
        let slot = build.object(layout.size, layout.align());
        let tuple = Address::slot(slot, layout.align());
        for (index, (value, ty_scalar)) in inputs.into_iter().flatten().enumerate() {
            let field = tuple.offset(build, self.layouts.tuple_offset(ty, output_index(index)?));
            build.store_memory(ty_scalar, value, field.memory);
        }
        // The template has no instructions. Preserve the default volatile
        // memory effect and keep the tied values opaque to the backend.
        self.program.black_box_assembly = true;
        let address = build.memory_address(tuple.memory);
        build.black_box(address);
        self.objects.insert(result, slot);
        Ok(())
    }

    pub(super) fn scalar_assembly(
        &mut self,
        op: ScalarAssembly,
        [first, second]: [Option<(Operand, Ty)>; 2],
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        self.program.scalar_assembly |= 1 << op.tag();
        Ok(match op {
            ScalarAssembly::ReadFlags => {
                let slot = build.slot(Ty::I64);
                let output = build.memory_address(Memory::Slot(slot));
                build.body.insts.push(Inst::AssemblyFlags(true, output));
                Some(build.load(Ty::I64, slot))
            }
            ScalarAssembly::WriteFlags => {
                build.body.insts.push(Inst::AssemblyFlags(
                    false,
                    first.ok_or(Missing("first assembly input"))?.0,
                ));
                None
            }
            ScalarAssembly::Bit(action, wide) => {
                let address = first.ok_or(Missing("first assembly input"))?.0;
                let (index, actual) = second.ok_or(Missing("second assembly input"))?;
                let expected = if wide { Ty::I64 } else { Ty::I32 };
                let index = if actual == expected {
                    index
                } else {
                    build.copy(expected, index)
                };
                let slot = build.slot(Ty::U8);
                let output = build.memory_address(Memory::Slot(slot));
                build
                    .body
                    .insts
                    .push(Inst::AssemblyBit(action, wide, [address, index, output]));
                Some(build.load(Ty::U8, slot))
            }
            ScalarAssembly::RegisterBarrier { .. } => unreachable!(),
        })
    }
}
