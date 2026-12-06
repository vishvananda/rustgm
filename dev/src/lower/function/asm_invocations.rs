//! Checked pointer inputs, scalar register operands and vector inputs/outputs.
//! Output snapshots precede the CFG's ordered destination writes; dialect and
//! memory effects remain explicit in each backend template.
use super::super::global_assembly::{immediate, literal};
use super::{Address, Lower, Selected};
use crate::{
    body::assembly::{self, OperandClass, Piece, Template},
    lower::context::Representation,
    lowir::{
        asm::{
            self as lowir, Clobber, Draft, FixedRegister, Gpr, Kind, Memory, Output, Registers,
            Wide,
        },
        program::{MemorySpan, Operand, Value},
        vocabulary::{Convert, Type},
    },
    syntax::assembly::{self as syntax, ClobberBank, PhysicalRegister, Register},
    types::{Kind as TypeKind, Primitive, Store},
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
        let mut clobbers = Vec::new();
        assembly::profile::flags(
            data,
            instruction,
            assembly::profile::Profile::Native,
            |operand| {
                let ordinal = u32::try_from(bindings.len() + clobbers.len())
                    .map_err(|_| "too many assembly operands")?;
                if let Some(register) = discarded_clobber(operand) {
                    clobbers.push((ordinal, register));
                    return Ok(());
                }
                let (kind, registers) = self.assembly_operand(id, ordinal, operand)?;
                let output = if operand.discarded_output {
                    Output::Discard
                } else if operand.output.is_some() {
                    Output::Snapshot
                } else {
                    Output::None
                };
                let input = operand.input.is_some()
                    || matches!(
                        operand.class,
                        OperandClass::StaticSymbol(_) | OperandClass::Label
                    );
                bindings.push((kind, registers, input, output, operand.late));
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
        for (kind, registers, input, output, late) in bindings {
            draft.bind(kind, registers, input, output, late)?;
        }
        for &(_, register) in &clobbers {
            draft.clobber(register)?;
        }
        let mut options = instruction.options;
        let selector = if operands
            .iter()
            .any(|operand| operand.class == OperandClass::Label)
        {
            // The body CFG owns the unreachable fallthrough when Rust says noreturn.
            options &= !syntax::NORETURN;
            let slot = self.builder.slot(Type::U32)?;
            let pointer = self.builder.address(Operand::Slot(slot))?;
            self.arguments.push(pointer);
            draft.bind(
                Kind::ExitTag,
                Registers::Default,
                false,
                Output::Snapshot,
                true,
            )?;
            Some(pointer)
        } else {
            None
        };
        abi_clobbers(&mut draft, options, operands)?;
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
                    &clobbers,
                    self.context.types,
                )?;
            } else {
                draft.text(&template.text)?;
            }
        }
        let template = finish_template(draft, options)?;
        self.builder.asm(template, &self.arguments)?;
        if let Some(pointer) = selector {
            self.builder
                .load(Type::U32, pointer.operand)
                .map(Selected::Runtime)
        } else {
            Ok(Selected::Unit)
        }
    }
    fn assembly_operand(
        &mut self,
        id: u32,
        ordinal: u32,
        operand: &assembly::Operand,
    ) -> Result<(Kind, Registers), &'static str> {
        let register = match operand.class {
            OperandClass::Immediate => {
                self.assembly_immediate(operand)?;
                return Ok((Kind::Immediate, Registers::Default));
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
                return Ok((Kind::Symbol, Registers::Default));
            }
            OperandClass::StaticSymbol(id) => {
                let global = self.context.static_data(id)?;
                self.arguments.push(Value {
                    ty: Type::Ptr,
                    operand: Operand::Global(global),
                });
                return Ok((Kind::Symbol, Registers::Default));
            }
            OperandClass::Label => {
                let tag = ordinal
                    .checked_add(1)
                    .ok_or("assembly label tag exhausted")?;
                self.arguments
                    .push(self.builder.integer(Type::I32, u128::from(tag))?);
                return Ok((Kind::Label, Registers::Default));
            }
            OperandClass::Register(register) => register,
        };
        let registers = match register.physical() {
            Some(PhysicalRegister::General(base)) => {
                Registers::Fixed(FixedRegister::General(Gpr::from_base(base)?))
            }
            Some(PhysicalRegister::Vector(base)) => Registers::Fixed(FixedRegister::Vector(base)),
            Some(PhysicalRegister::Mask(number)) => Registers::Fixed(FixedRegister::Mask(number)),
            Some(PhysicalRegister::Clobber(..)) => {
                return Err(crate::support::initial_assembly::EXPLICIT);
            }
            None if register == Register::Zmm => Registers::Zmm,
            None => Registers::Default,
        };
        let Some(ty) = operand.ty else {
            return Ok((discarded_kind(register)?, registers));
        };
        let kind = self.assembly_kind(register, ty, operand.output.is_some())?;
        if let Some(input) = operand.input {
            let value = self.assembly_input(input, kind, ty)?;
            self.arguments.push(value);
        }
        if operand.output.is_some() {
            let slot = match self.context.representation(ty)? {
                Representation::Scalar(native) => self.builder.slot(match kind {
                    Kind::Integer(word)
                    | Kind::Abcd(word)
                    | Kind::Mask(word)
                    | Kind::VectorScalar(word) => word,
                    _ => native,
                })?,
                Representation::Object(span) if kind.is_vector() => {
                    if let Kind::VectorScalar(word) = kind {
                        self.builder.slot(word)?
                    } else {
                        self.builder.object_slot(span)?
                    }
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
        Ok((kind, registers))
    }
    fn assembly_input(
        &mut self,
        input: crate::body::ir::ValueId,
        kind: Kind,
        ty: crate::types::TypeId,
    ) -> Result<Value, &'static str> {
        let selected = self.value(input)?;
        match kind {
            Kind::VectorScalar(Type::U32)
                if ty == crate::types::TypeId::primitive(Primitive::F16) =>
            {
                let Selected::Object(address) = selected else {
                    return Err("half-precision register input lacks its exact payload");
                };
                let bits = self.builder.load(Type::U16, address.operand)?;
                self.builder.convert(Convert::Zext, Type::U32, bits)
            }
            Kind::Integer(native) | Kind::Abcd(native) | Kind::VectorScalar(native) => {
                self.register_word(selected.runtime()?, native)
            }
            Kind::Pointer => selected.runtime(),
            Kind::Mask(native) => {
                let value = selected.runtime()?;
                if value.ty.bits() == native.bits() {
                    self.register_word(value, native)
                } else {
                    self.builder.convert(Convert::Zext, native, value)
                }
            }
            Kind::Vector | Kind::WideVector(_) => match selected {
                Selected::Object(snapshot) => self.pointer(snapshot),
                Selected::Runtime(value) if kind == Kind::Vector && value.ty == Type::I128 => {
                    let slot = Operand::Slot(self.builder.slot(Type::I128)?);
                    self.builder.store(value, slot)?;
                    self.builder.address(slot)
                }
                _ => Err("assembly vector input lacks its snapshot storage"),
            },
            Kind::Immediate | Kind::Symbol | Kind::Label | Kind::ExitTag => {
                Err("expected an assembly register")
            }
        }
    }
    fn assembly_immediate(&mut self, operand: &assembly::Operand) -> Result<(), &'static str> {
        let input = operand
            .input
            .ok_or("assembly const operand lost its input")?;
        let ty = operand.ty.ok_or("assembly const operand lost its type")?;
        let value = self.value(input)?.runtime()?;
        let bits = self
            .builder
            .integer_bits(value)
            .ok_or("assembly const was not evaluated")?;
        let bits = immediate(self.primitive(ty)?, bits)?;
        self.arguments.push(self.builder.integer(Type::I128, bits)?);
        Ok(())
    }
    fn register_word(&mut self, value: Value, native: Type) -> Result<Value, &'static str> {
        if value.ty == native {
            return Ok(value);
        }
        // Crossing a scalar register bank preserves the bits through an owned snapshot.
        let align = native.bits() / 8;
        let slot = self.builder.object_slot(MemorySpan {
            bytes: u64::from(align),
            align,
        })?;
        let address = Operand::Slot(slot);
        self.builder.store(value, address)?;
        self.builder.load(native, address)
    }
    fn assembly_kind(
        &mut self,
        register: Register,
        ty: crate::types::TypeId,
        output: bool,
    ) -> Result<Kind, &'static str> {
        if register.class() == Register::Kreg {
            if matches!(
                self.context.types.kind(ty),
                Some(TypeKind::Pointer { .. } | TypeKind::Function { .. })
            ) {
                return Ok(Kind::Mask(Type::I64));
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
            if self.context.types.kind(ty) == Some(TypeKind::Primitive(Primitive::F16)) {
                // The backend moves the low 32 bits with MOVD. The Rust operand
                // exposes the low 16 and writes back only those two bytes.
                return Ok(Kind::VectorScalar(Type::U32));
            }
            let error = assembly::profile::class(register).unwrap_or(XMM);
            return match self.context.representation(ty)? {
                Representation::Scalar(
                    native @ (Type::I32 | Type::U32 | Type::I64 | Type::F32 | Type::F64),
                ) => Ok(Kind::VectorScalar(native)),
                Representation::Scalar(Type::Ptr) => Ok(Kind::VectorScalar(Type::I64)),
                Representation::Scalar(Type::I128) => Ok(Kind::Vector),
                Representation::Object(span) if span.bytes <= u64::from(maximum) => {
                    match span.bytes {
                        16 => Ok(Kind::Vector),
                        32 => Ok(Kind::WideVector(Wide::Ymm)),
                        64 => Ok(Kind::WideVector(Wide::Zmm)),
                        _ => Err(error),
                    }
                }
                _ => Err(error),
            };
        }
        match self.context.representation(ty)? {
            Representation::Scalar(float @ (Type::F32 | Type::F64)) => {
                let native = if float == Type::F32 {
                    Type::U32
                } else {
                    Type::I64
                };
                Ok(if register == Register::Abcd {
                    Kind::Abcd(native)
                } else {
                    Kind::Integer(native)
                })
            }
            Representation::Scalar(
                native @ (Type::I8
                | Type::U8
                | Type::I16
                | Type::U16
                | Type::I32
                | Type::U32
                | Type::I64
                | Type::Ptr),
            ) => Ok(match register {
                Register::Abcd => Kind::Abcd(native),
                _ if native == Type::Ptr => Kind::Pointer,
                _ => Kind::Integer(native),
            }),
            _ if output => Err(OUTPUT),
            _ => Err(GENERAL),
        }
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
}
fn finish_template(draft: Draft<'_>, options: u16) -> Result<lowir::AssemblyId, &'static str> {
    let mut properties = if options & syntax::PURE == 0 {
        lowir::SIDE_EFFECT
    } else {
        lowir::DUPLICABLE
    };
    if options & syntax::NOSTACK == 0 {
        properties |= lowir::STACK | lowir::RED_ZONE;
    }
    if options & syntax::MAY_UNWIND != 0 {
        properties |= lowir::UNWIND;
    }
    if options & syntax::NORETURN != 0 {
        properties |= lowir::NORETURN;
    }
    let writes = if options & syntax::PRESERVES_FLAGS == 0 {
        STATUS
    } else {
        0
    };
    let memory = if options & syntax::NOMEM != 0 {
        Memory::None
    } else if options & syntax::READONLY != 0 {
        Memory::ReadOnly
    } else {
        Memory::ReadWrite
    };
    draft.finish_memory(
        properties,
        READS,
        writes,
        options & syntax::ATT_SYNTAX != 0,
        memory,
    )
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
    let (mut general, mut vector, mut masks) = (0_u16, 0_u32, 0_u8);
    for operand in operands {
        if (operand.discarded_output || operand.output.is_some())
            && let OperandClass::Register(register) = operand.class
        {
            match register.physical() {
                Some(PhysicalRegister::General(base)) => general |= 1 << base,
                Some(PhysicalRegister::Vector(base)) => vector |= 1 << base,
                Some(PhysicalRegister::Mask(number)) => masks |= 1 << number,
                None | Some(PhysicalRegister::Clobber(..)) => {}
            }
        }
    }
    let sysv = options & syntax::CLOBBER_SYSV != 0;
    for base in [0, 1, 2, 6, 7, 8, 9, 10, 11] {
        if general & (1 << base) == 0 && (sysv || !matches!(base, 6 | 7)) {
            let register = FixedRegister::General(Gpr::from_base(base)?);
            draft.bind(
                Kind::Integer(Type::I64),
                Registers::Fixed(register),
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
                Registers::Fixed(FixedRegister::Vector(number)),
                false,
                Output::Discard,
                true,
            )?;
        }
    }
    for number in 0..8 {
        if masks & (1 << number) == 0 {
            draft.bind(
                Kind::Mask(Type::U16),
                Registers::Fixed(FixedRegister::Mask(number)),
                false,
                Output::Discard,
                true,
            )?;
        }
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
            bytes: 2,
            xmm: false,
            ..
        } => Kind::Integer(Type::U16),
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
        Register::Abcd => Kind::Abcd(Type::I64),
        Register::Xmm
        | Register::Explicit {
            bytes: 16,
            xmm: true,
            ..
        } => Kind::Vector,
        Register::Ymm
        | Register::Explicit {
            bytes: 32,
            xmm: true,
            ..
        } => Kind::WideVector(Wide::Ymm),
        Register::Zmm
        | Register::Explicit {
            bytes: 64,
            xmm: true,
            ..
        } => Kind::WideVector(Wide::Zmm),
        Register::Kreg | Register::ExplicitMask(_) => Kind::Mask(Type::U16),
        Register::Clobber(..) | Register::Explicit { .. } => {
            return Err(crate::support::initial_assembly::EXPLICIT);
        }
    })
}
fn discarded_clobber(operand: &assembly::Operand) -> Option<Clobber> {
    let OperandClass::Register(register) = operand.class else {
        return None;
    };
    if !operand.discarded_output {
        return None;
    }
    let (bank, number) = register.fixed_clobber()?;
    match bank {
        ClobberBank::X87 => Some(Clobber::X87(number)),
        ClobberBank::Mmx => Some(Clobber::Mmx(number)),
        ClobberBank::Tile => Some(Clobber::Tile(number)),
        ClobberBank::MaskZero => None,
    }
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
    clobbers: &[(u32, Clobber)],
    types: &Store,
) -> Result<(), &'static str> {
    let mut cursor = 0;
    for piece in pieces {
        let start = piece.start as usize;
        if start < cursor {
            return Err("assembly placeholders lost their checked order");
        }
        literal(draft, template.text.get(cursor..start))?;
        let operand = operands
            .get(piece.operand as usize)
            .ok_or("assembly placeholder names a stale operand")?;
        let (bits, offset) = view(operand, piece.modifier, types)?;
        let before = clobbers.partition_point(|&(ordinal, _)| ordinal < piece.operand);
        if clobbers
            .get(before)
            .is_some_and(|&(ordinal, _)| ordinal == piece.operand)
        {
            return Err("assembly placeholder names a clobber");
        }
        let before = u32::try_from(before).map_err(|_| "too many assembly clobbers")?;
        draft.operand_use_at(piece.operand - before, bits, offset)?;
        cursor = piece.end as usize;
    }
    literal(draft, template.text.get(cursor..))
}
fn view(
    operand: &assembly::Operand,
    modifier: u8,
    types: &Store,
) -> Result<(u16, u8), &'static str> {
    let OperandClass::Register(register) = operand.class else {
        return Ok((0, 0));
    };
    Ok(match modifier {
        0 => (default_view(register, operand.ty, types), 0),
        b'l' => (8, 0),
        b'h' => (8, 8),
        b'x' if assembly::profile::vector_bytes(register).is_some() => (128, 0),
        b'x' => (16, 0),
        b'e' => (32, 0),
        b'r' => (64, 0),
        b'y' => (256, 0),
        b'z' => (512, 0),
        _ => return Err("assembly placeholder lost its checked register view"),
    })
}
fn default_view(register: Register, ty: Option<crate::types::TypeId>, types: &Store) -> u16 {
    match register {
        Register::Ymm => 256,
        Register::Zmm => 512,
        Register::General | Register::Abcd
            if matches!(
                ty.and_then(|ty| types.kind(ty)),
                Some(TypeKind::Primitive(
                    Primitive::I16
                        | Primitive::U16
                        | Primitive::I32
                        | Primitive::U32
                        | Primitive::F32
                ))
            ) =>
        {
            64
        }
        _ => 0,
    }
}
