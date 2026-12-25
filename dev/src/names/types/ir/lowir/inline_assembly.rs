use super::model::{Inst, OperandKind};
use super::{
    Body, Builder, Convert, DefId, End, HashMap, Layout, Lower, Memory, Operand, Primitive,
    Procedure, Rvalue, Shape, SignatureId, Slot, Symbol, Ty, TypeId, UNIT, ValueId, model,
};
use crate::assembly::{
    ASM_ATT, ASM_NOMEM, ASM_NOSTACK, ASM_PRESERVES_FLAGS, ASM_PURE, ASM_READONLY, AssemblyRegister,
    ExplicitRegister,
    template::{Constraint, Modifier, OperandClass, Piece, Template},
};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;
use crate::source::output_index;
use std::io::{self, Write};
use std::sync::Arc;

mod x86;
pub(super) use x86::X86Immediates;

pub(super) struct Assembly {
    pub(super) template: Arc<Template>,
    pub(super) carriers: Box<[Carrier]>,
    first: u32,
}

pub(super) enum Argument {
    Value(Operand),
    Constant(u32),
    Function(DefId),
    Static(u32),
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Argument>() == 8);

#[derive(Clone, Copy)]
pub(super) struct Carrier {
    pub(super) ty: Ty,
    pub(super) storage: Option<Layout>,
}

#[derive(Default)]
pub(super) struct Results {
    assemblies: HashMap<ValueId, usize>,
    locations: Vec<(Slot, Operand)>,
}

pub(super) const GPRS: [&str; 16] = [
    "rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13",
    "r14", "r15",
];

impl Assembly {
    pub(super) fn arguments(&self) -> std::ops::Range<usize> {
        let first = self.first as usize;
        first..first + self.argument_count()
    }

    fn argument_count(&self) -> usize {
        usize::from(self.template.inputs)
            + usize::from(self.template.outputs)
            + usize::from(self.template.labels)
            + usize::from(self.template.labels != 0)
    }

    pub(super) fn write(
        &self,
        out: &mut impl Write,
        prefix: &str,
        index: usize,
        global: bool,
    ) -> io::Result<()> {
        let Template {
            options,
            operands,
            pieces,
            text,
            ..
        } = &*self.template;
        let dialect = if options & ASM_ATT != 0 {
            "att"
        } else {
            "intel"
        };
        let memory = match options & (ASM_NOMEM | ASM_READONLY) {
            ASM_NOMEM => "none",
            ASM_READONLY => "read",
            _ => "readwrite",
        };
        let properties = if options & ASM_PURE != 0 { 2 } else { 1 }
            | if options & ASM_NOSTACK == 0 { 12 } else { 0 }
            | if self.template.may_unwind() { 16 } else { 0 }
            | if self.template.diverges() { 32 } else { 0 };
        let flags = if options & ASM_PRESERVES_FLAGS == 0 {
            7
        } else {
            0
        };
        let (properties, registers, flags) = if global {
            (1, 0, 0)
        } else {
            (properties, 24, flags)
        };
        writeln!(
            out,
            "assembly @{prefix}asm{index} {dialect} {memory} {properties} {registers} {flags} {} {{",
            self.argument_count()
        )?;

        let mut argument = 0;
        let mut indices = [0; crate::assembly::template::MAX_OPERANDS];
        let mut count = 0;
        for (index, (constraint, carrier)) in operands.iter().zip(&self.carriers).enumerate() {
            if constraint
                .class
                .explicit()
                .and_then(crate::assembly::ExplicitRegister::clobber_bank)
                .is_some()
            {
                continue;
            }
            indices[index] = count;
            count += 1;
            let input = index_for(
                &mut argument,
                constraint.input || constraint.class == OperandClass::Label,
            );
            let output = index_for(&mut argument, constraint.output && !constraint.discard);
            write_operand(out, *constraint, *carrier, input, output)?;
        }
        if self.template.labels != 0 {
            writeln!(out, "  operand i32 -1 {argument} 66 0 0 {{\n  }}")?;
        }
        self.write_clobbers(out)?;
        for &piece in pieces {
            match piece {
                Piece::Text(start, end) => {
                    write!(out, "  text \"")?;
                    write_assembly_text(out, &text[start as usize..end as usize])?;
                    writeln!(out, "\"")?;
                }
                Piece::Operand(index, modifier) => {
                    let (width, offset) = match modifier {
                        Modifier::Default
                            if matches!(
                                operands[usize::from(index)].class,
                                OperandClass::Register(
                                    AssemblyRegister::General | AssemblyRegister::Abcd
                                )
                            ) && self.carriers[usize::from(index)].ty.width() < 64 =>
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
                    };
                    let index = usize::from(index);
                    let format = match operands[index].class {
                        OperandClass::Register(_) => 0,
                        OperandClass::Constant | OperandClass::Symbol => 1,
                        OperandClass::Label => 3,
                    };
                    writeln!(out, "  use {} {format} {width} {offset}", indices[index])?;
                }
            }
        }
        writeln!(out, "}}")
    }

    fn write_clobbers(&self, out: &mut impl Write) -> io::Result<()> {
        let outputs = self
            .template
            .operands
            .iter()
            .filter(|operand| operand.output)
            .filter_map(|operand| operand.class.explicit());
        if self.template.clobber_abis.is_empty() {
            for register in outputs {
                if let Some(bank) = register.clobber_bank() {
                    write_clobber(out, register, bank)?;
                }
            }
            return Ok(());
        }
        let written = outputs.fold(0, |bits, register| bits | register.overlap_bit());
        for register in ExplicitRegister::call_clobbers(self.template.clobber_abis.includes_sysv())
        {
            if let Some(bank) = register.clobber_bank() {
                write_clobber(out, register, bank)?;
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
                write_operand(out, constraint, Carrier { ty, storage: None }, -1, -1)?;
            }
        }
        Ok(())
    }
}

fn write_clobber(out: &mut impl Write, register: ExplicitRegister, bank: &str) -> io::Result<()> {
    if bank == "st" {
        writeln!(out, "  clobber st({})", register.number())
    } else {
        writeln!(out, "  clobber {bank}{}", register.number())
    }
}

pub(super) fn write_assembly_text(out: &mut impl Write, text: &str) -> io::Result<()> {
    for ch in text.chars() {
        match ch {
            '\n' => out.write_all(b"\\n")?,
            '\r' => out.write_all(b"\\r")?,
            '\t' => out.write_all(b"\\t")?,
            '"' => out.write_all(b"\\\"")?,
            '\\' => out.write_all(b"\\\\")?,
            _ => write!(out, "{ch}")?,
        }
    }
    Ok(())
}

fn index_for(index: &mut i32, present: bool) -> i32 {
    if present {
        let current = *index;
        *index += 1;
        current
    } else {
        -1
    }
}

fn write_operand(
    out: &mut impl Write,
    constraint: Constraint,
    carrier: Carrier,
    input: i32,
    output: i32,
) -> io::Result<()> {
    if carrier.ty == Ty::Object {
        let storage = carrier
            .storage
            .ok_or(crate::source::Missing("inline assembly storage"))?;
        write!(out, "  operand obj<{}x{}>", storage.size, storage.align())?;
    } else {
        write!(out, "  operand {}", carrier.ty)?;
    }
    let access = u8::from(constraint.input || constraint.class == OperandClass::Label)
        | (u8::from(constraint.output) << 1);
    let from_storage = u8::from(constraint.input && carrier.storage.is_some());
    let to_storage =
        u8::from(constraint.output && !constraint.discard && carrier.storage.is_some());
    writeln!(
        out,
        " {input} {output} {access} {from_storage} {to_storage} {{"
    )?;
    let early = u8::from(constraint.output && !constraint.late);
    match constraint.class {
        OperandClass::Register(register) => {
            writeln!(out, "    alternative 1 {early} -1 {{")?;
            write_registers(out, register)?;
        }
        OperandClass::Constant => writeln!(out, "    alternative 4 0 -1 {{")?,
        OperandClass::Symbol => writeln!(out, "    alternative 8 0 -1 {{")?,
        OperandClass::Label => writeln!(out, "    alternative 16 0 -1 {{")?,
    }
    writeln!(out, "    }}\n  }}")
}

fn write_registers(out: &mut impl Write, register: AssemblyRegister) -> io::Result<()> {
    use AssemblyRegister::{Abcd, Byte, General, Mask, Xmm, Ymm, Zmm};
    if let Some(fixed) = register.explicit() {
        let index = fixed.number();
        match fixed.class() {
            General | Byte => {
                if fixed.is_high_byte() {
                    writeln!(out, "      group ({}:8)", GPRS[usize::from(index)])?;
                } else {
                    writeln!(out, "      group ({}:0)", GPRS[usize::from(index)])?;
                }
            }
            Xmm => writeln!(out, "      group (xmm{index}:0)")?,
            Ymm => writeln!(out, "      group (ymm{index}:0)")?,
            Zmm => writeln!(out, "      group (zmm{index}:0)")?,
            Mask => writeln!(out, "      group (k{index}:0)")?,
            _ => unreachable!("clobber-only register has no value constraint"),
        }
    } else {
        match register {
            General | Byte | Abcd => {
                let count = if register == Abcd { 3 } else { GPRS.len() };
                for (index, name) in GPRS[..count].iter().enumerate() {
                    if !matches!(index, 3..=5) {
                        writeln!(out, "      group ({name}:0)")?;
                    }
                }
            }
            Xmm | Ymm | Zmm | Mask => {
                let (prefix, range) = match register {
                    Xmm => ("xmm", 0..16),
                    Ymm => ("ymm", 0..16),
                    Zmm => ("zmm", 0..32),
                    Mask => ("k", 1..8),
                    _ => unreachable!(),
                };
                for index in range {
                    writeln!(out, "      group ({prefix}{index}:0)")?;
                }
            }
            _ => unreachable!(),
        }
    }
    Ok(())
}

impl Lower<'_> {
    pub(super) fn standalone_assembly(&mut self, body: &Body) -> LowerResult<u32> {
        use crate::names::types::constants::Value as Constant;

        let model = &self.source.model;
        let (template, operands) = model.values[body.values.indices()]
            .iter()
            .find_map(|value| match value.kind {
                Rvalue::InlineAssembly(template, operands) => Some((template, operands)),
                _ => None,
            })
            .ok_or(Missing("standalone assembly template"))?;
        let template = self.source.inline_assembly[template as usize].clone();
        let inputs = &model.arguments[operands as usize..][..usize::from(template.inputs)];
        let first = output_index(self.program.inline_arguments.len())?;
        let mut carriers = Vec::with_capacity(inputs.len());
        for (&input, constraint) in inputs.iter().zip(&template.operands) {
            let value = model.value(body, input);
            let carrier = self.inline_carrier(constraint.class, Some(value.ty));
            carriers.push(carrier);
            let argument = match constraint.class {
                OperandClass::Symbol => self.assembly_symbol(body, input)?,
                OperandClass::Constant => {
                    let Some(Constant::Scalar(bits)) = self.source.evaluated_operand(body, input)
                    else {
                        unreachable!("checked assembly constant");
                    };
                    let bits = self.assembly_constant(value.ty, u128::from_ne_bytes(bits));
                    let index = output_index(self.program.assembly_constants.len())?;
                    self.program.assembly_constants.push(bits.to_ne_bytes());
                    Argument::Constant(index)
                }
                _ => unreachable!("checked standalone assembly operand"),
            };
            self.program.inline_arguments.push(argument);
        }
        let index = output_index(self.program.inline_assembly.len())?;
        self.program.inline_assembly.push(Assembly {
            template,
            carriers: carriers.into_boxed_slice(),
            first,
        });
        Ok(index)
    }

    pub(super) fn inline_assembly(
        &mut self,
        body: &Body,
        (id, ty): (ValueId, TypeId),
        (template, first): (u32, u32),
        build: &mut Builder,
    ) -> LowerResult<()> {
        let asm = self.source.inline_assembly[template as usize].clone();
        let model = &self.source.model;
        let mut inputs = model.arguments[first as usize..first as usize + usize::from(asm.inputs)]
            .iter()
            .copied();
        let output_types = match self.source.types.get(ty) {
            Shape::Tuple(types) => self.source.types.lists.get(types),
            _ => &[],
        };
        let mut outputs = output_types.iter().copied();
        let mut carriers = Vec::with_capacity(asm.operands.len());
        let first = output_index(self.program.inline_arguments.len())?;

        if !output_types.is_empty() {
            let results = self.inline_results.get_or_insert_with(Box::default);
            results.assemblies.insert(id, results.locations.len());
        }

        let mut label = 0;
        for constraint in &asm.operands {
            let input = if constraint.input {
                Some(inputs.next().ok_or(Missing("assembly input"))?)
            } else {
                None
            };
            let output = if constraint.output && !constraint.discard {
                Some(outputs.next().ok_or(Missing("assembly output"))?)
            } else {
                None
            };
            let typed = input.map(|value| model.value(body, value).ty).or(output);
            let carrier = self.inline_carrier(constraint.class, typed);
            carriers.push(carrier);
            if let Some(input) = input {
                let argument =
                    self.inline_argument(body, input, constraint.class, carrier, build)?;
                self.program.inline_arguments.push(argument);
            }
            if constraint.class == OperandClass::Label {
                label += 1;
                let tag = build.int(label);
                self.program.inline_arguments.push(Argument::Value(tag));
            }
            if output.is_some() {
                let slot = if let Some(layout) = carrier.storage {
                    build.object(layout.size, layout.align())
                } else {
                    build.slot(carrier.ty)
                };
                let address = build.memory_address(Memory::Slot(slot));
                self.inline_results
                    .as_mut()
                    .ok_or(Missing("assembly result table"))?
                    .locations
                    .push((slot, address));
                self.program.inline_arguments.push(Argument::Value(address));
            }
        }
        if asm.labels != 0 {
            let slot = build.slot(Ty::U32);
            let address = build.memory_address(Memory::Slot(slot));
            self.inline_results
                .as_mut()
                .ok_or(Missing("assembly result table"))?
                .locations
                .push((slot, address));
            self.program.inline_arguments.push(Argument::Value(address));
        }
        let index = output_index(self.program.inline_assembly.len())?;
        self.program.inline_assembly.push(Assembly {
            template: asm,
            carriers: carriers.into_boxed_slice(),
            first,
        });
        build.body.insts.push(Inst::InlineAssembly(index));
        Ok(())
    }

    fn inline_argument(
        &mut self,
        body: &Body,
        input: ValueId,
        class: OperandClass,
        carrier: Carrier,
        build: &mut Builder,
    ) -> LowerResult<Argument> {
        let value = self.source.model.value(body, input);
        if class == OperandClass::Symbol {
            return self.assembly_symbol(body, input);
        }
        if let Some(layout) = carrier.storage {
            let slot = if let Some(&slot) = self.objects.get(&input) {
                slot
            } else {
                // A 128-bit scalar lives in the value table. Preserve its bits
                // in a distinct slot for each vector register input.
                let original = self.ty(value.ty).0;
                let scalar = self.values[input.index()].ok_or(Missing("wide assembly input"))?;
                let slot = build.object(layout.size, layout.align());
                build.store(original, scalar, slot);
                slot
            };
            return Ok(Argument::Value(build.memory_address(Memory::Slot(slot))));
        }
        let original = self.ty(value.ty).0;
        let value = self.values[input.index()].ok_or(Missing("scalar operand"))?;
        let value = if class == OperandClass::Constant {
            let bits = match value.kind() {
                OperandKind::Small(bits) => u128::from(bits),
                OperandKind::Literal(id) => {
                    u128::from_ne_bytes(build.body.literals[id as usize].bits)
                }
                _ => unreachable!("evaluated asm const must be an immediate"),
            };
            build.int(self.assembly_constant(self.source.model.value(body, input).ty, bits))
        } else if original == Ty::F16 && carrier.ty == Ty::U32 {
            // The low half carries the exact f16 payload, including NaN bits.
            build.convert(Convert::ZExt, Ty::U32, original, value)
        } else if self.program.hosted() && original == Ty::Ptr && carrier.ty == Ty::I64 {
            // In hosted builds, scalar ptr->i64 copy avoids an 8-byte stack-slot
            // round-trip while still preventing CPPGM's -O2/-O3 inliner from
            // substituting a bare global symbol directly into an inline-asm
            // register operand. Standalone course text keeps the existing slot
            // conversion for XMM pointer operands.
            build.copy(Ty::I64, value)
        } else if original != carrier.ty {
            let size = original.width() / 8;
            let temporary = build.object(u64::from(size), size);
            build.store(original, value, temporary);
            build.load(carrier.ty, temporary)
        } else {
            value
        };
        Ok(Argument::Value(value))
    }

    fn assembly_symbol(&mut self, body: &Body, input: ValueId) -> LowerResult<Argument> {
        let value = self.source.model.value(body, input);
        let Rvalue::AssemblySymbol(def) = value.kind else {
            unreachable!()
        };
        Ok(
            if matches!(self.source.types.get(value.ty), Shape::Item(..)) {
                let target = self.source.callable_in(body.def, value.ty).unwrap_or(def);
                Argument::Function(self.addressable_callable(target)?)
            } else {
                let Memory::Global(index) = self.static_address(def)?.memory else {
                    unreachable!()
                };
                Argument::Static(index)
            },
        )
    }

    fn assembly_constant(&self, ty: TypeId, bits: u128) -> u128 {
        let (ty, signed) = self.ty(ty);
        let shift = 128 - ty.width();
        if signed {
            let signed = i128::from_ne_bytes((bits << shift).to_ne_bytes());
            u128::from_ne_bytes((signed >> shift).to_ne_bytes())
        } else {
            bits
        }
    }

    fn inline_carrier(&self, class: OperandClass, ty: Option<TypeId>) -> Carrier {
        use AssemblyRegister::{Byte, Mask, Xmm, Ymm, Zmm};
        let register = match class {
            OperandClass::Constant => {
                return Carrier {
                    ty: Ty::I128,
                    storage: None,
                };
            }
            OperandClass::Symbol => {
                return Carrier {
                    ty: Ty::Ptr,
                    storage: None,
                };
            }
            OperandClass::Label => {
                return Carrier {
                    ty: Ty::I32,
                    storage: None,
                };
            }
            OperandClass::Register(register) => register,
        };
        let class = register
            .explicit()
            .map_or(register, crate::assembly::ExplicitRegister::class);
        if let Some(ty) = ty {
            if let Some(layout) = self.object_layout(ty) {
                return Carrier {
                    ty: if layout.vector_128() {
                        Ty::V128
                    } else {
                        Ty::Object
                    },
                    storage: Some(layout),
                };
            }
            let ty = self.ty(ty).0;
            let native = match (class, ty) {
                (Xmm | Ymm | Zmm, Ty::Ptr) => Ty::I64,
                // In hosted builds, cppgm's -O2/-O3 inliner can substitute a
                // global symbol address directly into a `ptr` register operand,
                // where register lowering rejects a bare symbol. Carrying
                // pointer register operands as `i64` keeps symbol materialization
                // explicit and optimizes to the same register move.
                (_, Ty::Ptr) if self.program.hosted() => Ty::I64,
                (Xmm | Ymm | Zmm, Ty::F16) => Ty::U32,
                (Xmm | Ymm | Zmm, Ty::I128 | Ty::F128) => {
                    return Carrier {
                        ty: Ty::V128,
                        storage: Some(Layout::scalar(16)),
                    };
                }
                _ => ty,
            };
            Carrier {
                ty: native,
                storage: None,
            }
        } else {
            let ty = match class {
                Byte => Ty::U8,
                Xmm | Ymm | Zmm => Ty::V128,
                Mask => Ty::U16,
                _ => Ty::I64,
            };
            Carrier { ty, storage: None }
        }
    }

    pub(super) fn inline_output(
        &mut self,
        (id, ty): (ValueId, TypeId),
        (packet, output): (ValueId, u8),
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        let results = self
            .inline_results
            .as_ref()
            .ok_or(Missing("assembly result table"))?;
        let (slot, address) = results.locations[results.assemblies[&packet] + usize::from(output)];
        Ok(if self.object_layout(ty).is_some() {
            self.objects.insert(id, slot);
            None
        } else {
            Some(build.load_memory(self.ty(ty).0, Memory::Pointer(address)))
        })
    }
}

impl Results {
    pub(super) fn clear(&mut self) {
        self.assemblies.clear();
        self.locations.clear();
    }
}
