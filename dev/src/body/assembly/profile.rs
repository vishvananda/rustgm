//! The initial assembly profile and its memory/register extension share
//! one check order over a body's payload. Its texts
//! are `support::initial_assembly`'s, which every reader shares as well.
use super::{Instruction, Operand, OperandClass, Payload, Template};
use crate::{
    body::ir::ValueId,
    support::initial_assembly::{
        ABCD, ABCD_VIEWS, BYTE, Comments, EXPLICIT, GPR_VIEWS, KREG, MODIFIER, OUTPUT,
        VECTOR_VIEWS, YMM, ZMM, option,
    },
    syntax::assembly::{CLOBBER_ABIS, MAY_UNWIND, NAKED, RAW, Register},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Profile {
    Transport,
    Native,
}

/// The text of a register class the profile never admits.
pub(crate) const fn class(register: Register) -> Option<&'static str> {
    match register {
        Register::Abcd => Some(ABCD),
        Register::Byte => Some(BYTE),
        Register::Explicit { .. } | Register::ExplicitMask(_) | Register::Clobber(..) => {
            Some(EXPLICIT)
        }
        Register::Ymm => Some(YMM),
        Register::Zmm => Some(ZMM),
        Register::Kreg => Some(KREG),
        Register::General | Register::Xmm => None,
    }
}
/// Admit one instruction in the profile's order: options in bit order, then
/// each operand in operand order (its output first, then its class), then
/// the modifiers, then comments other than `#` over the joined templates.
/// `input` decides each `reg` or `xmm_reg` input's type.
pub(crate) fn admit(
    data: &Payload,
    instruction: &Instruction,
    mut input: impl FnMut(Register, ValueId) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    checked(data, instruction, None, |operand| {
        if operand.discarded_output {
            return Err(OUTPUT);
        }
        let (Some(value), None) = (operand.input, operand.output) else {
            return Err(OUTPUT);
        };
        input(operand.register()?, value)
    })
}
/// The extension retains integer/vector register inputs and ordered outputs,
/// with explicit memory and purity promises.
pub(crate) fn flags(
    data: &Payload,
    instruction: &Instruction,
    profile: Profile,
    mut operand: impl FnMut(&Operand) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    checked(data, instruction, Some(profile), |value| {
        if value.input.is_none()
            && value.output.is_none()
            && !matches!(
                value.class,
                OperandClass::StaticSymbol(_) | OperandClass::Label
            )
            && !value.discarded_output
        {
            return Err(OUTPUT);
        }
        operand(value)
    })
}
fn checked(
    data: &Payload,
    instruction: &Instruction,
    profile: Option<Profile>,
    mut check: impl FnMut(&Operand) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    if profile.is_none() && instruction.options & CLOBBER_ABIS != 0 {
        return Err("assembly clobber ABI is outside this source profile");
    }
    if profile.is_none() && instruction.options & MAY_UNWIND != 0 {
        return Err("unwinding assembly is outside this source profile");
    }
    if profile != Some(Profile::Native) && instruction.options & NAKED != 0 {
        return Err("naked assembly is outside this source profile");
    }
    match profile {
        Some(_) => {
            crate::support::initial_assembly::flags_option(instruction.options)?;
        }
        None => option(instruction.options)?,
    }
    let operands = data
        .operands
        .get(instruction.operands.start as usize..instruction.operands.end as usize)
        .ok_or("assembly operand range is invalid")?;
    if profile.is_some() {
        crate::support::initial_assembly::effects(
            instruction.options,
            operands.iter().any(|operand| operand.output.is_some()),
        )?;
    }
    for operand in operands {
        check(operand)?;
        if !matches!(operand.class, OperandClass::Register(_))
            && (profile == Some(Profile::Native)
                || profile == Some(Profile::Transport)
                    && matches!(
                        operand.class,
                        OperandClass::Immediate
                            | OperandClass::FunctionSymbol
                            | OperandClass::StaticSymbol(_)
                            | OperandClass::Label
                    ))
        {
            continue;
        }
        let register = operand.register()?;
        if profile == Some(Profile::Native)
            && operand.discarded_output
            && register.fixed_clobber().is_some()
        {
            continue;
        }
        if !(profile.is_some()
            && matches!(
                register,
                Register::Explicit { .. }
                    | Register::ExplicitMask(_)
                    | Register::Byte
                    | Register::Abcd
                    | Register::Ymm
                    | Register::Zmm
                    | Register::Kreg
            ))
            && let Some(form) = class(register)
        {
            return Err(form);
        }
    }
    // The pinned native assembler parses GAS line and block comments itself.
    if profile == Some(Profile::Native) {
        return Ok(());
    }
    let templates = data
        .templates
        .get(instruction.templates.start as usize..instruction.templates.end as usize)
        .ok_or("assembly template range is invalid")?;
    let pieces = |template: &Template| {
        data.pieces
            .get(template.pieces.start as usize..template.pieces.end as usize)
            .ok_or("assembly piece range is invalid")
    };
    for template in templates {
        let pieces = pieces(template)?;
        if instruction.options & RAW != 0 && !pieces.is_empty() {
            return Err("source raw assembly template has parsed placeholders");
        }
        if pieces.iter().any(|piece| {
            piece.modifier != 0
                && !(profile == Some(Profile::Transport)
                    && source_view(operands.get(piece.operand as usize), piece.modifier))
        }) {
            return Err(MODIFIER);
        }
    }
    if profile == Some(Profile::Transport) {
        return Ok(());
    }
    let mut comments = Comments::default();
    for template in templates {
        let spans = pieces(template)?
            .iter()
            .map(|piece| (piece.start, piece.end));
        comments.template(&template.text, spans)?;
    }
    Ok(())
}

fn source_view(operand: Option<&Operand>, modifier: u8) -> bool {
    match operand.map(|operand| operand.class) {
        Some(OperandClass::Register(Register::General)) => GPR_VIEWS.contains(&modifier),
        Some(OperandClass::Register(Register::Abcd)) => ABCD_VIEWS.contains(&modifier),
        Some(OperandClass::Register(Register::Xmm | Register::Ymm | Register::Zmm)) => {
            VECTOR_VIEWS.contains(&modifier)
        }
        _ => false,
    }
}

/// The register class's maximum vector payload width in bytes.
pub(crate) const fn vector_bytes(register: Register) -> Option<u8> {
    match register.class() {
        Register::Xmm => Some(16),
        Register::Ymm => Some(32),
        Register::Zmm => Some(64),
        _ => None,
    }
}

/// Widths admitted by the integer-register extension, on the course target.
const fn integer_bytes(primitive: crate::types::Primitive) -> Option<u8> {
    use crate::types::Primitive;
    match primitive {
        Primitive::I32 | Primitive::U32 => Some(4),
        Primitive::I64 | Primitive::U64 | Primitive::Isize | Primitive::Usize => Some(8),
        _ => None,
    }
}

pub(crate) fn register_word_bytes(
    types: &crate::types::Store,
    register: Register,
    ty: crate::types::TypeId,
) -> Option<u8> {
    use crate::types::{Kind, Primitive};
    let Some(Kind::Primitive(primitive)) = types.kind(ty) else {
        return (matches!(
            register,
            Register::General | Register::Abcd | Register::Explicit { xmm: false, .. }
        ) && thin_pointer(types, ty))
        .then_some(8);
    };
    match register {
        Register::Byte
        | Register::Explicit {
            bytes: 1,
            xmm: false,
            ..
        } if matches!(primitive, Primitive::I8 | Primitive::U8) => Some(1),
        Register::Explicit {
            bytes: 2,
            xmm: false,
            ..
        } if matches!(primitive, Primitive::I16 | Primitive::U16) => Some(2),
        Register::General | Register::Abcd
            if matches!(primitive, Primitive::I16 | Primitive::U16) =>
        {
            Some(2)
        }
        Register::General
        | Register::Abcd
        | Register::Explicit {
            xmm: false,
            bytes: 2 | 4 | 8,
            ..
        } => match primitive {
            Primitive::F32 => Some(4),
            Primitive::F64 => Some(8),
            _ => integer_bytes(primitive),
        },
        _ => None,
    }
}

pub(crate) fn thin_pointer(types: &crate::types::Store, ty: crate::types::TypeId) -> bool {
    use crate::types::Kind;
    match types.kind(ty) {
        Some(Kind::Pointer { pointee, .. }) => types.is_sized(pointee) == Some(true),
        Some(Kind::Function { .. }) => true,
        _ => false,
    }
}

pub(crate) fn vector_scalar(types: &crate::types::Store, ty: crate::types::TypeId) -> bool {
    use crate::types::{Kind, Primitive};
    match types.kind(ty) {
        Some(Kind::Primitive(Primitive::F32 | Primitive::F64)) => true,
        Some(Kind::Primitive(primitive)) => integer_bytes(primitive).is_some(),
        _ => thin_pointer(types, ty),
    }
}

pub(crate) const fn mask_bytes(primitive: crate::types::Primitive) -> Option<u8> {
    use crate::types::Primitive;
    match primitive {
        Primitive::I8 | Primitive::U8 => Some(1),
        Primitive::I16 | Primitive::U16 => Some(2),
        _ => integer_bytes(primitive),
    }
}
