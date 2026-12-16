use super::{
    ASM_NOMEM, ASM_NOSTACK, ASM_PRESERVES_FLAGS, ASM_PURE, ASM_RAW, ASM_READONLY, Arc, Argument,
    Assembly, AssemblyRegister, Builder, End, FixedOperands, Inst, Lower, Memory, Operand,
    OperandClass, OperandType, Primitive, Procedure, SignatureId, Symbol, Template, Ty, TypeId,
    UNIT, fixed_register, register_class,
};
use crate::names::types::ir::lowir::LowerResult;
use crate::names::types::x86_intrinsics::{
    Condition, Immediate, Instruction, MachineEncoding, MemoryOperand, OpcodeFormat,
};
use crate::numeric::FloatType;
use crate::source::Missing;
use crate::source::output_index;
use std::fmt::Write as _;

impl Lower<'_> {
    pub(super) fn encoded_procedure(
        &mut self,
        symbol: Symbol,
        signature: SignatureId,
        operation: MachineEncoding,
        (instruction, immediates): (Instruction, [u8; 4]),
        (parameters, result): (&[TypeId], TypeId),
    ) -> LowerResult<Procedure> {
        let mut build = Builder::new(1);
        let first = output_index(self.program.inline_arguments.len())?;
        let legacy_status = match operation.format {
            OpcodeFormat::LegacyStatus(condition) => Some(condition),
            _ => None,
        };
        let mask_result = matches!(instruction.result, OperandType::Mask(_))
            || matches!(instruction.result, OperandType::Flag) && legacy_status.is_none();
        let mask_pair = matches!(instruction.result, OperandType::MaskPair(_));
        let half = matches!(instruction.result, OperandType::Float(FloatType::F16));
        let result_ty = self.ty(result).0;
        let hidden = u32::from(self.object_layout(result).is_some());
        let scalar = (hidden == 0 && result != UNIT).then(|| build.slot(result_ty));
        let mut operands = FixedOperands {
            constraints: Vec::with_capacity(5),
            carriers: Vec::with_capacity(5),
        };
        if let OperandType::MaskPair(kind) = instruction.result {
            let ty = Primitive::Integer(kind).ty();
            let scalar = self.ty(ty).0;
            for index in 0..2 {
                let offset = self.layouts.tuple_offset(result, output_index(index)?);
                let base = Operand::parameter(0);
                let pointer = if offset == 0 {
                    base
                } else {
                    let offset = build.int(u128::from(offset));
                    build.byte_index(base, offset)
                };
                operands.push(
                    self,
                    fixed_register(gpr_name(scalar, index))?,
                    Some(ty),
                    false,
                    true,
                );
                self.program.inline_arguments.push(Argument::Value(pointer));
            }
            for register in ["k2", "k3"] {
                operands.push(self, fixed_register(register)?, None, false, true);
            }
        } else if result != UNIT {
            let class = if scalar.is_some()
                && !matches!(
                    instruction.result,
                    OperandType::Float(FloatType::F32 | FloatType::F64)
                ) {
                fixed_register(gpr_name(result_ty, 0))?
            } else {
                fixed_vector_register(instruction.result, 0)?
            };
            operands.push(self, class, Some(result), operation.tied.is_some(), true);
            if let Some(tied) = operation.tied {
                self.program
                    .inline_arguments
                    .push(Argument::Value(Operand::parameter(
                        hidden + u32::from(tied),
                    )));
            }
            let output = scalar.map_or_else(
                || Operand::parameter(0),
                |slot| build.memory_address(Memory::Slot(slot)),
            );
            self.program.inline_arguments.push(Argument::Value(output));
        }

        let mut assembly = String::new();
        if half {
            assembly.push_str("vmovd xmm0, eax\n");
            operands.push(self, fixed_register("xmm0")?, None, false, true);
        }
        if let Some(index) = operation.vvvv {
            let count = operands.constraints.len();
            self.encoded_source(
                &mut operands,
                &mut assembly,
                (parameters, instruction.inputs),
                index,
                1,
                hidden,
            )?;
            if matches!(operation.memory, MemoryOperand::Gather(_)) {
                let constraint = &mut operands.constraints[count];
                constraint.output = true;
                constraint.late = true;
                constraint.discard = true;
            }
        }
        let rm = if matches!(operation.memory, MemoryOperand::Gather(_)) {
            2
        } else {
            1 + u8::from(operation.vvvv.is_some())
        };
        self.encoded_source(
            &mut operands,
            &mut assembly,
            (parameters, instruction.inputs),
            operation.rm,
            rm,
            hidden,
        )?;
        let base = match operation.memory {
            MemoryOperand::Store(base) | MemoryOperand::Gather(base) => Some(base),
            MemoryOperand::Scatter { base, index } => {
                self.encoded_source(
                    &mut operands,
                    &mut assembly,
                    (parameters, instruction.inputs),
                    index,
                    2,
                    hidden,
                )?;
                Some(base)
            }
            _ => None,
        };
        if let Some(base) = base {
            self.encoded_source(
                &mut operands,
                &mut assembly,
                (parameters, instruction.inputs),
                base,
                0,
                hidden,
            )?;
        }

        if let Some((index, _)) = operation.mask {
            let ty = parameters[usize::from(index)];
            let scalar = self.ty(ty).0;
            operands.push(
                self,
                fixed_register(gpr_name(scalar, 3))?,
                Some(ty),
                true,
                false,
            );
            self.program
                .inline_arguments
                .push(Argument::Value(Operand::parameter(
                    hidden + u32::from(index),
                )));
            writeln!(
                assembly,
                "{} k1, {}",
                mask_move(scalar),
                if scalar.width() == 64 { "rsi" } else { "esi" }
            )
            .map_err(|_| Missing("assembly spelling"))?;
        }
        if mask_result || operation.mask.is_some() {
            operands.push(self, fixed_register("k1")?, None, false, true);
        }
        write_encoding(
            &mut assembly,
            operation,
            instruction.inputs,
            immediates,
            if mask_pair {
                2
            } else {
                u8::from(mask_result || legacy_status.is_some())
            },
        )?;
        if mask_result {
            let register = if result_ty.width() == 64 {
                "rax"
            } else {
                "eax"
            };
            let mask_ty = if matches!(instruction.result, OperandType::Flag) {
                Ty::U16
            } else {
                result_ty
            };
            write!(assembly, "\n{} {register}, k1", mask_move(mask_ty))
                .map_err(|_| Missing("assembly spelling"))?;
        } else if half {
            assembly.push_str("\nvmovd eax, xmm0");
        } else if mask_pair {
            assembly.push_str("\nkmovw eax, k2\nkmovw ecx, k3");
        } else if let Some(condition) = legacy_status {
            let test = match condition {
                Condition::Eq => "sete al\nsetnp dl\nand al, dl",
                Condition::Ne => "setne al\nsetp dl\nor al, dl",
                Condition::Lt => "setb al\nsetnp dl\nand al, dl",
                Condition::Le => "setbe al\nsetnp dl\nand al, dl",
                Condition::Gt => "seta al",
                Condition::Ge => "setae al",
            };
            write!(assembly, "\n{test}\nmovzx eax, al")
                .map_err(|_| Missing("assembly spelling"))?;
            if !matches!(condition, Condition::Gt | Condition::Ge) {
                operands.push(self, fixed_register("dl")?, None, false, true);
            }
        }
        let options = ASM_RAW
            | ASM_NOSTACK
            | if operation.flags {
                0
            } else {
                ASM_PRESERVES_FLAGS
            }
            | match operation.memory {
                MemoryOperand::None if !operation.fp_environment => ASM_NOMEM | ASM_PURE,
                MemoryOperand::None => ASM_NOMEM,
                MemoryOperand::Read | MemoryOperand::Gather(_) => ASM_READONLY,
                MemoryOperand::Store(_) | MemoryOperand::Scatter { .. } => 0,
            };
        let template = Template::parse(
            &assembly,
            &[],
            operands.constraints.into_boxed_slice(),
            (options, crate::assembly::template::ClobberAbis::default()),
        )
        .map_err(|_| Missing("generated assembly template"))?;
        let index = output_index(self.program.inline_assembly.len())?;
        self.program.inline_assembly.push(Assembly {
            template: Arc::new(template),
            carriers: operands.carriers.into_boxed_slice(),
            first,
        });
        build.body.insts.push(Inst::InlineAssembly(index));
        let value = scalar.map(|slot| build.load(result_ty, slot));
        build.end(End::Return(value));
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }

    fn encoded_source(
        &mut self,
        operands: &mut FixedOperands,
        assembly: &mut String,
        (parameters, kinds): (&[TypeId], &[OperandType]),
        index: u8,
        register: u8,
        hidden: u32,
    ) -> LowerResult<()> {
        let ty = parameters[usize::from(index)];
        let kind = kinds[usize::from(index)];
        let class = match kind {
            OperandType::Float(FloatType::F16) => {
                let gpr = if register == 1 { "ecx" } else { "edx" };
                writeln!(assembly, "vmovd xmm{register}, {gpr}")
                    .map_err(|_| Missing("assembly spelling"))?;
                operands.push(
                    self,
                    fixed_vector_register(kind, register)?,
                    None,
                    false,
                    true,
                );
                fixed_register(gpr_name(Ty::F16, usize::from(register)))?
            }
            OperandType::Integer(_) => {
                fixed_register(gpr_name(self.ty(ty).0, usize::from(register)))?
            }
            OperandType::Address(..) => fixed_register(gpr_name(Ty::I64, usize::from(register)))?,
            _ => fixed_vector_register(kind, register)?,
        };
        operands.push(self, class, Some(ty), true, false);
        self.program
            .inline_arguments
            .push(Argument::Value(Operand::parameter(
                hidden + u32::from(index),
            )));
        Ok(())
    }
}

fn write_encoding(
    output: &mut String,
    encoding: MachineEncoding,
    kinds: &[OperandType],
    immediates: [u8; 4],
    destination: u8,
) -> LowerResult<()> {
    let MachineEncoding {
        map,
        prefix,
        opcode,
        length,
        vvvv,
        mask,
        ..
    } = encoding;
    let rm = 1 + u8::from(vvvv.is_some());
    let inverted_v = 15 - u8::from(vvvv.is_some());
    let p0 = 0xf0 | map;
    let p1 = (inverted_v << 3) | 0x04 | prefix;
    let mut p2 = 0x08 | (length << 5);
    if let Some((_, zero)) = mask {
        p2 |= 1 | (u8::from(zero) << 7);
    }
    let mut immediate = None;
    let mut scale = 0;
    let mut values = immediates.into_iter();
    for kind in kinds {
        let OperandType::Immediate(kind) = kind else {
            continue;
        };
        let value = values.next().ok_or(Missing("encoded assembly immediate"))?;
        match kind {
            Immediate::Byte
            | Immediate::I8Byte
            | Immediate::U8Byte
            | Immediate::Predicate
            | Immediate::I8Predicate
            | Immediate::U8Predicate
            | Immediate::RoundMode
            | Immediate::RoundControl => {
                immediate = Some(value);
            }
            Immediate::Rounding if value >= 8 => p2 = (p2 & !0x60) | 0x10 | ((value - 8) << 5),
            Immediate::Sae | Immediate::MantissaSae if value & 8 != 0 => {
                p2 = (p2 & !0x60) | 0x10;
            }
            Immediate::Scale | Immediate::I8Scale => {
                scale = u8::try_from(value.trailing_zeros())
                    .map_err(|_| Missing("encoded assembly scale"))?;
            }
            _ => {}
        }
    }
    let (reg, rm) = if encoding.reversed_modrm {
        (rm, destination)
    } else {
        (destination, rm)
    };
    let mod_rm = match encoding.memory {
        MemoryOperand::None => 0xc0 | (reg << 3) | rm,
        MemoryOperand::Read | MemoryOperand::Store(_) => (reg << 3) | rm,
        MemoryOperand::Gather(_) => 0x04,
        MemoryOperand::Scatter { .. } => 0x0c,
    };
    output.push_str(".byte ");
    match encoding.format {
        OpcodeFormat::Evex => write!(output, "0x62, 0x{p0:02x}, 0x{p1:02x}, 0x{p2:02x}, ")
            .map_err(|_| Missing("assembly spelling"))?,
        OpcodeFormat::Vex => write_vex_prefix(output, map, prefix, length, inverted_v)?,
        OpcodeFormat::LegacyCompare if immediate.is_some_and(|value| value > 7) => {
            // The SSE declaration is also the entry point for the AVX wrapper.
            // Predicates 8 through 31 require VCMP with the old destination as src1.
            write_vex_prefix(output, map, prefix, 0, 15)?;
        }
        OpcodeFormat::Legacy | OpcodeFormat::LegacyCompare | OpcodeFormat::LegacyStatus(_) => {
            write_legacy_prefix(output, map, prefix);
        }
    }
    write!(output, "0x{opcode:02x}, 0x{mod_rm:02x}").map_err(|_| Missing("assembly spelling"))?;
    if let Some(value) = immediate {
        write!(output, ", 0x{value:02x}").map_err(|_| Missing("assembly spelling"))?;
    }
    if matches!(
        encoding.memory,
        MemoryOperand::Gather(_) | MemoryOperand::Scatter { .. }
    ) {
        // VSIB uses vector register 2 as the index and RAX as the base.
        write!(output, ", 0x{:02x}", (scale << 6) | 0x10)
            .map_err(|_| Missing("assembly spelling"))?;
    }
    Ok(())
}

fn write_vex_prefix(
    out: &mut String,
    map: u8,
    prefix: u8,
    length: u8,
    inverted_v: u8,
) -> LowerResult<()> {
    let p0 = 0xe0 | map;
    let p1 = (prefix & 0x83) | (inverted_v << 3) | (length << 2);
    write!(out, "0xc4, 0x{p0:02x}, 0x{p1:02x}, ").map_err(|_| Missing("assembly spelling"))
}

fn write_legacy_prefix(out: &mut String, map: u8, prefix: u8) {
    if prefix & 0x40 != 0 {
        out.push_str("0x66, ");
    }
    out.push_str(match prefix & 0x03 {
        1 => "0x66, ",
        2 => "0xf3, ",
        3 => "0xf2, ",
        _ => "",
    });
    if prefix & 0x80 != 0 {
        out.push_str("0x48, ");
    }
    out.push_str(match map {
        0 => "",
        1 => "0x0f, ",
        2 => "0x0f, 0x38, ",
        3 => "0x0f, 0x3a, ",
        _ => unreachable!("legacy opcode map"),
    });
}

fn fixed_vector_register(kind: OperandType, register: u8) -> LowerResult<OperandClass> {
    let registers = match register_class(kind) {
        OperandClass::Register(AssemblyRegister::Xmm) => ["xmm0", "xmm1", "xmm2"],
        OperandClass::Register(AssemblyRegister::Ymm) => ["ymm0", "ymm1", "ymm2"],
        OperandClass::Register(AssemblyRegister::Zmm) => ["zmm0", "zmm1", "zmm2"],
        _ => unreachable!(),
    };
    fixed_register(registers[usize::from(register)])
}

fn mask_move(ty: Ty) -> &'static str {
    match ty.width() {
        8 | 16 => "kmovw",
        32 => "kmovd",
        64 => "kmovq",
        _ => unreachable!(),
    }
}

fn gpr_name(ty: Ty, index: usize) -> &'static str {
    match ty.width() {
        8 => ["al", "cl", "dl", "sil"][index],
        16 => ["ax", "cx", "dx", "si"][index],
        32 => ["eax", "ecx", "edx", "esi"][index],
        64 => ["rax", "rcx", "rdx", "rsi"][index],
        _ => unreachable!(),
    }
}
