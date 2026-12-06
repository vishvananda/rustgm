//! Inline assembly columns: v13 admits the initial profile; v14 additionally
//! carries integer outputs, exact fixed GPR aliases and full-register views.
use super::{Input, Writer, crates, id, option, range, s, write};
use crate::support::initial_assembly as profile;
const UNTYPED: u32 = u32::MAX;

pub(super) fn assembly_write(
    out: &mut Writer,
    rows: &s::Assembly,
    policies: bool,
) -> Result<(), &'static str> {
    write(out, &rows.instructions, instruction_write)?;
    write(out, &rows.templates, |out, row| {
        out.string(&row.text)?;
        range(out, row.pieces)
    })?;
    write(out, &rows.pieces, |out, row| {
        for value in [row.start, row.end, row.operand] {
            id(out, value)?;
        }
        out.u8(row.modifier)
    })?;
    write(
        out,
        &rows.operands,
        if policies {
            |out, row| operand_write(out, row, true)
        } else {
            |out, row| operand_write(out, row, false)
        },
    )
}
pub(super) fn assembly_read(read: &mut Input<'_, '_>) -> Result<s::Assembly, &'static str> {
    Ok(s::Assembly {
        instructions: read.list(crates::MAX_COMPONENTS, 23, instruction_read)?,
        templates: read.list(crates::MAX_COMPONENTS, 12, |read| {
            Ok(s::AssemblyTemplate {
                text: super::operation_columns::text_read(read)?,
                pieces: read.range()?,
            })
        })?,
        pieces: read.list(crates::MAX_COMPONENTS, 13, piece_read)?,
        operands: read.list(crates::MAX_COMPONENTS, 8, operand_read)?,
    })
}
fn instruction_write(out: &mut Writer, row: &s::AssemblyInstruction) -> Result<(), &'static str> {
    id(out, row.site)?;
    range(out, row.templates)?;
    range(out, row.operands)?;
    out.u16(row.options)?;
    out.u8(match row.safety {
        s::CallSafety::Safe => 0,
        s::CallSafety::ExplicitUnsafeBlock => 1,
        s::CallSafety::UnsafeFunction => 2,
    })
}
fn instruction_read(read: &mut Input<'_, '_>) -> Result<s::AssemblyInstruction, &'static str> {
    let site = read.id()?;
    let templates = read.range()?;
    let operands = read.range()?;
    let options = read.reader.u16()?;
    profile::source_options(options, read.profile.declaration_policies())?;
    let safety = match read.reader.u8()? {
        0 => return Err("source inline assembly has no unsafe context"),
        1 => s::CallSafety::ExplicitUnsafeBlock,
        2 => s::CallSafety::UnsafeFunction,
        _ => return Err("unknown source inline assembly safety"),
    };
    Ok(s::AssemblyInstruction {
        site,
        templates,
        operands,
        options,
        safety,
    })
}
fn piece_read(read: &mut Input<'_, '_>) -> Result<s::AssemblyPiece, &'static str> {
    let (start, end, operand) = (read.id()?, read.id()?, read.id()?);
    let modifier = read.reader.u8()?;
    if modifier != 0
        && !(read.profile.declaration_policies()
            && (profile::ABCD_VIEWS.contains(&modifier)
                || profile::VECTOR_VIEWS.contains(&modifier)))
    {
        return Err(profile::MODIFIER);
    }
    Ok(s::AssemblyPiece {
        start,
        end,
        operand,
        modifier,
    })
}
fn operand_write(
    out: &mut Writer,
    row: &s::AssemblyOperand,
    policies: bool,
) -> Result<(), &'static str> {
    // Tag four has an exact fixed-register payload only in version fourteen.
    let tag = match row.class {
        s::AssemblyClass::General => 0,
        s::AssemblyClass::Abcd if policies => 1,
        s::AssemblyClass::Abcd => return Err(profile::ABCD),
        s::AssemblyClass::Byte if policies => 2,
        s::AssemblyClass::Byte => return Err(profile::BYTE),
        s::AssemblyClass::Vector => 3,
        s::AssemblyClass::Explicit { .. } => 4,
        s::AssemblyClass::Ymm => 5,
        s::AssemblyClass::Zmm => 6,
        s::AssemblyClass::Kreg => 7,
        s::AssemblyClass::Immediate if policies => 8,
        s::AssemblyClass::Immediate => return Err(profile::CONST_OPERAND),
        s::AssemblyClass::FunctionSymbol if policies => 9,
        s::AssemblyClass::StaticSymbol(_) if policies => 10,
        s::AssemblyClass::FunctionSymbol | s::AssemblyClass::StaticSymbol(_) => {
            return Err(profile::SYM_OPERAND);
        }
        s::AssemblyClass::Label if policies => 11,
        s::AssemblyClass::Label => return Err(profile::LABEL_OPERAND),
        s::AssemblyClass::ExplicitMask(_) if policies => 12,
        s::AssemblyClass::X87(_) if policies => 13,
        s::AssemblyClass::Mmx(_) if policies => 14,
        s::AssemblyClass::Tile(_) if policies => 15,
        s::AssemblyClass::ExplicitMask(_)
        | s::AssemblyClass::X87(_)
        | s::AssemblyClass::Mmx(_)
        | s::AssemblyClass::Tile(_) => {
            return Err(profile::EXPLICIT);
        }
    };
    out.u8(tag)?;
    if let s::AssemblyClass::Explicit { base, bytes, xmm } = row.class {
        out.u8(base)?;
        out.u8(bytes)?;
        out.u8(u8::from(xmm))?;
    }
    if let s::AssemblyClass::StaticSymbol(declaration) = row.class {
        id(out, declaration.0)?;
    }
    if let s::AssemblyClass::ExplicitMask(number)
    | s::AssemblyClass::X87(number)
    | s::AssemblyClass::Mmx(number)
    | s::AssemblyClass::Tile(number) = row.class
    {
        out.u8(number)?;
    }
    option(out, row.input)?;
    match row.output {
        s::AssemblyDestination::None => out.u8(0)?,
        s::AssemblyDestination::Place(place) => {
            out.u8(1)?;
            super::ir_nodes::place_write(out, place)?;
        }
        s::AssemblyDestination::Discard if policies => out.u8(2)?,
        s::AssemblyDestination::Discard => return Err(profile::OUTPUT),
    }
    let ty = match row.ty {
        Some(ty) => ty.0,
        None if policies && row.untyped() => UNTYPED,
        None => return Err("source assembly operand has no type"),
    };
    id(out, ty)?;
    out.u8(u8::from(row.late))
}
fn operand_read(read: &mut Input<'_, '_>) -> Result<s::AssemblyOperand, &'static str> {
    let class = match read.reader.u8()? {
        0 => s::AssemblyClass::General,
        1 if read.profile.declaration_policies() => s::AssemblyClass::Abcd,
        1 => return Err(profile::ABCD),
        2 if read.profile.declaration_policies() => s::AssemblyClass::Byte,
        2 => return Err(profile::BYTE),
        3 => s::AssemblyClass::Vector,
        4 if read.profile.declaration_policies() => s::AssemblyClass::Explicit {
            base: read.reader.u8()?,
            bytes: read.reader.u8()?,
            xmm: read.boolean()?,
        },
        5 if read.profile.declaration_policies() => s::AssemblyClass::Ymm,
        6 if read.profile.declaration_policies() => s::AssemblyClass::Zmm,
        7 if read.profile.declaration_policies() => s::AssemblyClass::Kreg,
        8 if read.profile.declaration_policies() => s::AssemblyClass::Immediate,
        8 => return Err(profile::CONST_OPERAND),
        9 if read.profile.declaration_policies() => s::AssemblyClass::FunctionSymbol,
        10 if read.profile.declaration_policies() => {
            s::AssemblyClass::StaticSymbol(crates::owner_catalog::DeclarationRef(read.id()?))
        }
        9 | 10 => return Err(profile::SYM_OPERAND),
        11 if read.profile.declaration_policies() => s::AssemblyClass::Label,
        11 => return Err(profile::LABEL_OPERAND),
        12 if read.profile.declaration_policies() => {
            s::AssemblyClass::ExplicitMask(read.reader.u8()?)
        }
        13 if read.profile.declaration_policies() => s::AssemblyClass::X87(read.reader.u8()?),
        14 if read.profile.declaration_policies() => s::AssemblyClass::Mmx(read.reader.u8()?),
        15 if read.profile.declaration_policies() => s::AssemblyClass::Tile(read.reader.u8()?),
        4 | 12..=15 => return Err(profile::EXPLICIT),
        _ => return Err("unknown source assembly register class"),
    };
    let input = read.option()?;
    let output = match read.reader.u8()? {
        0 => s::AssemblyDestination::None,
        1 if read.profile.declaration_policies() => {
            s::AssemblyDestination::Place(super::ir_nodes::place_read(read)?)
        }
        2 if read.profile.declaration_policies() => s::AssemblyDestination::Discard,
        _ => return Err(profile::OUTPUT),
    };
    let ty = read.id()?;
    let row = s::AssemblyOperand {
        class,
        input,
        output,
        ty: (ty != UNTYPED).then_some(super::g::TypeRef(ty)),
        late: read.boolean()?,
    };
    if row.ty.is_none() && (!read.profile.declaration_policies() || !row.untyped()) {
        return Err("source assembly operand has no type");
    }
    Ok(row)
}
