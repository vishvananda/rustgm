//! Checked pointer inputs, scalar register operands and vector inputs/outputs.
//! Output snapshots precede the CFG's ordered destination writes; dialect and
//! memory effects remain explicit in each backend template.
use super::{Address, Lower, Selected};
use crate::{
    body::assembly::{self, OperandClass, Piece, Template},
    lower::context::Representation,
    lowir::{
        asm::{self as lowir, Draft, FixedRegister, Gpr, Kind, Memory, Output, Wide},
        program::{Operand, Value},
        vocabulary::{Convert, Type},
    },
    syntax::assembly::{self as syntax, Register},
    types::Kind as TypeKind,
};

use crate::support::initial_assembly::OUTPUT;
use crate::support::initial_assembly::{GENERAL, KREG, XMM};
/// Status flags hold an undefined value on entry and DF is clear, so no
/// status read is needed; the template may depend on rounding control.
const READS: u8 = lowir::X87_CONTROL | lowir::MXCSR_CONTROL;
/// The x86 `preserves_flags` set: EFLAGS status, the x87 status word and the
/// MXCSR exception flags. DF must be clear on exit, so it is never written.
const STATUS: u8 = lowir::FLAGS | lowir::X87_STATUS | lowir::MXCSR_STATUS;

impl Lower<'_, '_, '_> {
    /// Lower one checked invocation to a fresh template and its `asm`.
    pub(super) fn assembly(&mut self, id: u32) -> Result<Selected, &'static str> {
        let body = self.body;
        let instruction = assembly::instruction(body, id)?;
        let data = body
            .assembly
            .as_deref()
            .ok_or("assembly effect has no retained body data")?;
        self.arguments.clear();
        let mut bindings = Vec::new();
        assembly::profile::flags(
            data,
            instruction,
            assembly::profile::Profile::Native,
            |operand| {
                let ordinal =
                    u32::try_from(bindings.len()).map_err(|_| "too many assembly operands")?;
                let (kind, fixed) = self.assembly_operand(id, ordinal, operand)?;
                let output = if operand.discarded_output {
                    Output::Discard
                } else if operand.output.is_some() {
                    Output::Snapshot
                } else {
                    Output::None
                };
                let input = operand.input.is_some()
                    || matches!(operand.class, OperandClass::StaticSymbol(_));
                bindings.push((kind, fixed, input, output, operand.late));
                Ok(())
            },
        )?;
        let templates = data
            .templates
            .get(instruction.templates.start as usize..instruction.templates.end as usize)
            .ok_or("assembly template range is invalid")?;
        let operands = data
            .operands
            .get(instruction.operands.start as usize..instruction.operands.end as usize)
            .ok_or("assembly operand range is invalid")?;
        let mut draft = self.context.output.assembly()?;
        for (kind, fixed, input, output, late) in bindings {
            draft.bind(kind, fixed.map(FixedRegister::General), input, output, late)?;
        }
        abi_clobbers(&mut draft, instruction.options, operands)?;
        for (index, template) in templates.iter().enumerate() {
            if index != 0 {
                draft.text("\n")?;
            }
            if instruction.options & syntax::RAW == 0 {
                text(
                    &mut draft,
                    template,
                    pieces(&data.pieces, template)?,
                    operands,
                )?;
            } else {
                draft.text(&template.text)?;
            }
        }
        let mut properties = if instruction.options & syntax::PURE == 0 {
            lowir::SIDE_EFFECT
        } else {
            lowir::DUPLICABLE
        };
        if instruction.options & syntax::NOSTACK == 0 {
            properties |= lowir::STACK | lowir::RED_ZONE;
        }
        if instruction.options & syntax::NORETURN != 0 {
            properties |= lowir::NORETURN;
        }
        let writes = if instruction.options & syntax::PRESERVES_FLAGS == 0 {
            STATUS
        } else {
            0
        };
        let memory = if instruction.options & syntax::NOMEM != 0 {
            Memory::None
        } else if instruction.options & syntax::READONLY != 0 {
            Memory::ReadOnly
        } else {
            Memory::ReadWrite
        };
        let template = draft.finish_memory(
            properties,
            READS,
            writes,
            instruction.options & syntax::ATT_SYNTAX != 0,
            memory,
        )?;
        self.builder.asm(template, &self.arguments)?;
        Ok(Selected::Unit)
    }
    fn assembly_operand(
        &mut self,
        id: u32,
        ordinal: u32,
        operand: &assembly::Operand,
    ) -> Result<(Kind, Option<Gpr>), &'static str> {
        let register = match operand.class {
            OperandClass::Immediate => {
                self.assembly_immediate(operand)?;
                return Ok((Kind::Immediate, None));
            }
            OperandClass::FunctionSymbol => {
                let id = operand
                    .input
                    .ok_or("assembly function symbol lost its item")?;
                let Selected::Item(instance) = self.value(id)? else {
                    return Err("assembly function symbol lost its selected identity");
                };
                let symbol = self.context.demand_reified(instance)?;
                self.arguments.push(Value {
                    ty: Type::Ptr,
                    operand: Operand::Symbol(symbol),
                });
                return Ok((Kind::Symbol, None));
            }
            OperandClass::StaticSymbol(id) => {
                let global = self.context.static_data(id)?;
                self.arguments.push(Value {
                    ty: Type::Ptr,
                    operand: Operand::Global(global),
                });
                return Ok((Kind::Symbol, None));
            }
            OperandClass::Register(register) => register,
        };
        let fixed = match register {
            Register::Explicit {
                base, xmm: false, ..
            } => Some(Gpr::from_base(base)?),
            _ => None,
        };
        let Some(ty) = operand.ty else {
            return Ok((discarded_kind(register)?, fixed));
        };
        let kind = self.assembly_kind(register, ty, operand.output.is_some())?;
        if let Some(input) = operand.input {
            let value = match kind {
                Kind::Integer(_) => self.value(input)?.runtime()?,
                Kind::Mask(native) => {
                    let value = self.value(input)?.runtime()?;
                    if value.ty == native {
                        value
                    } else {
                        self.builder.convert(Convert::Zext, native, value)?
                    }
                }
                _ => self.assembly_input(register, input)?,
            };
            self.arguments.push(value);
        }
        if operand.output.is_some() {
            let slot = match self.context.representation(ty)? {
                Representation::Scalar(native) => self.builder.slot(native)?,
                Representation::Object(span) if kind.is_vector() => {
                    self.builder.object_slot(span)?
                }
                _ => return Err(OUTPUT),
            };
            let pointer = self
                .builder
                .address(crate::lowir::program::Operand::Slot(slot))?;
            self.arguments.push(pointer);
            self.assembly_outputs
                .get_or_insert_with(Default::default)
                .insert((id, ordinal), pointer);
        }
        Ok((kind, fixed))
    }
    fn assembly_immediate(&mut self, operand: &assembly::Operand) -> Result<(), &'static str> {
        let input = operand
            .input
            .ok_or("assembly const operand lost its input")?;
        let ty = operand.ty.ok_or("assembly const operand lost its type")?;
        let (signed, width) = self
            .primitive(ty)?
            .integer()
            .ok_or("noninteger assembly constant")?;
        let value = self.value(input)?.runtime()?;
        let mut bits = self
            .builder
            .integer_bits(value)
            .ok_or("assembly const was not evaluated")?;
        if signed && width < 128 && bits & (1_u128 << (width - 1)) != 0 {
            bits |= u128::MAX << width;
        }
        self.arguments.push(self.builder.integer(Type::I128, bits)?);
        Ok(())
    }
    fn assembly_kind(
        &mut self,
        register: Register,
        ty: crate::types::TypeId,
        output: bool,
    ) -> Result<Kind, &'static str> {
        if register == Register::Kreg {
            if output {
                return Err(OUTPUT);
            }
            let Some(TypeKind::Primitive(primitive)) = self.context.types.kind(ty) else {
                return Err(KREG);
            };
            let width = assembly::profile::mask_bytes(primitive).ok_or(KREG)?;
            if width == 1 {
                return Ok(Kind::Mask(Type::U16));
            }
            let Representation::Scalar(native) = self.context.representation(ty)? else {
                return Err(KREG);
            };
            return Ok(Kind::Mask(native));
        }
        if let Some(maximum) = assembly::profile::vector_bytes(register) {
            let error = assembly::profile::class(register).unwrap_or(XMM);
            if !matches!(self.context.types.kind(ty), Some(TypeKind::Adt(..))) {
                return Err(error);
            }
            let Representation::Object(span) = self.context.representation(ty)? else {
                return Err(error);
            };
            if span.bytes > u64::from(maximum) {
                return Err(error);
            }
            return match span.bytes {
                16 => Ok(Kind::Vector),
                32 => Ok(Kind::WideVector(Wide::Ymm)),
                64 => Ok(Kind::WideVector(Wide::Zmm)),
                _ => Err(error),
            };
        }
        if let Some(TypeKind::Primitive(primitive)) = self.context.types.kind(ty)
            && let Some(bytes) = assembly::profile::register_integer_bytes(register, primitive)
        {
            if matches!(register, Register::Explicit { bytes: declared, .. } if declared != bytes) {
                return Err("assembly fixed register width differs from its integer operand");
            }
            let Representation::Scalar(native) = self.context.representation(ty)? else {
                return Err(GENERAL);
            };
            return Ok(Kind::Integer(native));
        }
        if output {
            return Err(OUTPUT);
        }
        Ok(Kind::Pointer)
    }
    pub(super) fn assembly_output(
        &mut self,
        effect: crate::body::ir::ValueId,
        operand: u32,
        ty: crate::types::TypeId,
    ) -> Result<Selected, &'static str> {
        let crate::body::ir::Rvalue::Assembly { instruction, .. } =
            self.body.values[effect.0 as usize].kind
        else {
            return Err("assembly output lost its effect");
        };
        let pointer = self
            .assembly_outputs
            .as_deref()
            .and_then(|outputs| outputs.get(&(instruction, operand)))
            .copied()
            .ok_or("assembly output lacks its native snapshot")?;
        match self.context.representation(ty)? {
            Representation::Scalar(native) => self
                .builder
                .load(native, pointer.operand)
                .map(Selected::Runtime),
            Representation::Object(span) => Ok(Selected::Object(Address {
                operand: pointer.operand,
                align: span.align,
            })),
            Representation::ScalarObject(_) => Err(OUTPUT),
        }
    }
    /// A raw pointer is captured by value; a vector passes its snapshot's address.
    fn assembly_input(
        &mut self,
        register: Register,
        input: crate::body::ir::ValueId,
    ) -> Result<crate::lowir::program::Value, &'static str> {
        let ty = self
            .body
            .values
            .get(input.0 as usize)
            .ok_or("assembly input lost its value")?
            .ty;
        let representation = self.context.representation(ty)?;
        match register {
            Register::General => {
                if !matches!(self.context.types.kind(ty), Some(TypeKind::Pointer { .. }))
                    || !matches!(representation, Representation::Scalar(Type::Ptr))
                {
                    return Err(GENERAL);
                }
                let value = self.value(input)?.runtime()?;
                if value.ty == Type::Ptr {
                    Ok(value)
                } else {
                    Err("assembly pointer input lost its scalar representation")
                }
            }
            Register::Xmm | Register::Ymm | Register::Zmm => {
                let maximum = assembly::profile::vector_bytes(register).ok_or(XMM)?;
                if !matches!(self.context.types.kind(ty), Some(TypeKind::Adt(..)))
                    || !matches!(representation, Representation::Object(span) if span.bytes <= u64::from(maximum) && matches!(span.bytes, 16 | 32 | 64))
                {
                    return Err(assembly::profile::class(register).unwrap_or(XMM));
                }
                let Selected::Object(snapshot) = self.value(input)? else {
                    return Err("assembly vector input lacks its snapshot storage");
                };
                self.pointer(snapshot)
            }
            Register::Abcd | Register::Byte | Register::Kreg | Register::Explicit { .. } => {
                Err(assembly::profile::class(register).unwrap_or(GENERAL))
            }
        }
    }
}
/// Rust ABI clobbers are late outputs. An explicit output owns its register
/// instead, and an input can share one of the implicit late outputs.
fn abi_clobbers(
    draft: &mut Draft<'_>,
    options: u16,
    operands: &[assembly::Operand],
) -> Result<(), &'static str> {
    if options & syntax::CLOBBER_ABIS == 0 || options & syntax::NORETURN != 0 {
        return Ok(());
    }
    let (mut general, mut vector) = (0_u16, 0_u32);
    for operand in operands {
        if (operand.discarded_output || operand.output.is_some())
            && let OperandClass::Register(Register::Explicit { base, xmm, .. }) = operand.class
        {
            if xmm {
                vector |= 1 << base;
            } else {
                general |= 1 << base;
            }
        }
    }
    let sysv = options & syntax::CLOBBER_SYSV != 0;
    for base in [0, 1, 2, 6, 7, 8, 9, 10, 11] {
        if general & (1 << base) == 0 && (sysv || !matches!(base, 6 | 7)) {
            let register = FixedRegister::General(Gpr::from_base(base)?);
            draft.bind(
                Kind::Integer(Type::I64),
                Some(register),
                false,
                Output::Discard,
                true,
            )?;
        }
    }
    // x87, MMX and tile registers are never allocated to Rust values by this
    // backend. The calling ABI remains in the CFG for the rest of its contract.
    for number in 0..32 {
        if vector & (1 << number) == 0 {
            draft.bind(
                Kind::Vector,
                Some(FixedRegister::Vector(number)),
                false,
                Output::Discard,
                true,
            )?;
        }
    }
    for number in 0..8 {
        draft.bind(
            Kind::Mask(Type::U16),
            Some(FixedRegister::Mask(number)),
            false,
            Output::Discard,
            true,
        )?;
    }
    Ok(())
}
fn discarded_kind(register: Register) -> Result<Kind, &'static str> {
    Ok(match register {
        Register::Byte
        | Register::Explicit {
            bytes: 1,
            xmm: false,
            ..
        } => Kind::Integer(Type::U8),
        Register::Explicit {
            bytes: 4,
            xmm: false,
            ..
        } => Kind::Integer(Type::U32),
        Register::General
        | Register::Explicit {
            bytes: 8,
            xmm: false,
            ..
        } => Kind::Integer(Type::I64),
        Register::Xmm => Kind::Vector,
        Register::Ymm => Kind::WideVector(Wide::Ymm),
        Register::Zmm => Kind::WideVector(Wide::Zmm),
        Register::Kreg => Kind::Mask(Type::U16),
        _ => return Err(assembly::profile::class(register).unwrap_or(OUTPUT)),
    })
}
fn pieces<'a>(all: &'a [Piece], template: &Template) -> Result<&'a [Piece], &'static str> {
    all.get(template.pieces.start as usize..template.pieces.end as usize)
        .ok_or("assembly piece range is invalid")
}
/// The template's literal text, with `{{` and `}}` unescaped, around its uses.
fn text(
    draft: &mut Draft<'_>,
    template: &Template,
    pieces: &[Piece],
    operands: &[assembly::Operand],
) -> Result<(), &'static str> {
    let mut cursor = 0;
    for piece in pieces {
        let start = piece.start as usize;
        if start < cursor {
            return Err("assembly placeholders lost their checked order");
        }
        literal(draft, template.text.get(cursor..start))?;
        let bits = match piece.modifier {
            b'e' => 32,
            b'r' => 64,
            _ => match operands
                .get(piece.operand as usize)
                .map(|operand| operand.class)
            {
                Some(OperandClass::Register(Register::Ymm)) => 256,
                Some(OperandClass::Register(Register::Zmm)) => 512,
                Some(_) => 0,
                None => return Err("assembly placeholder names a stale operand"),
            },
        };
        draft.operand_use_view(piece.operand, bits)?;
        cursor = piece.end as usize;
    }
    literal(draft, template.text.get(cursor..))
}
fn literal(draft: &mut Draft<'_>, text: Option<&str>) -> Result<(), &'static str> {
    let mut rest = text.ok_or("assembly placeholder lies outside its template")?;
    while let Some(at) = rest.find(['{', '}']) {
        let brace = &rest[at..=at];
        if rest.get(at + 1..at + 2) != Some(brace) {
            return Err("assembly template brace lost its checked escape");
        }
        draft.text(&rest[..=at])?;
        rest = &rest[at + 2..];
    }
    draft.text(rest)
}
