//! Version-thirteen inline assembly is rebuilt into the consumer's own body
//! payload. The consumer's validation checked its columns; every class,
//! CPU feature and lowering decision is re-proved here or at lowering.
use super::ImportedOriginals;
use crate::{
    body::{
        assembly::{Instruction, Operand, OperandClass, Payload, Piece, Template},
        ir::{Body, Rvalue, ValueId, ValueList},
    },
    sema::{
        bodies::assembly_values::{simd_operand, ymm_operand, zmm_operand},
        crates::SourceOriginal,
        model::Declarations,
        target_features::FeatureSet,
    },
    support::{crates::generics::source as s, initial_assembly::CONSTANT},
    syntax::{
        assembly::{ClobberBank, Register},
        ast::List,
    },
};

pub(super) fn value(view: &SourceOriginal<'_>, kind: s::ValueKind) -> Result<Rvalue, &'static str> {
    if let s::ValueKind::AssemblyOutput { effect, operand } = kind {
        if !view.rows().descriptor().profile().declaration_policies() {
            return Err("source assembly outputs require the version-fourteen body IR profile");
        }
        return Ok(Rvalue::AssemblyOutput {
            effect: ValueId(effect),
            operand,
        });
    }
    let s::ValueKind::Assembly {
        instruction,
        arguments,
    } = kind
    else {
        return Err("source assembly reconstruction belongs to another operation");
    };
    if !view.rows().descriptor().profile().body_nodes() {
        return Err("source inline assembly requires the version-thirteen body IR profile");
    }
    Ok(Rvalue::Assembly {
        instruction,
        arguments: ValueList {
            start: arguments.start,
            end: arguments.end,
        },
    })
}
/// Whether a cached assembly value is the one its row rebuilds; `None` for
/// every other pair of kinds.
pub(super) const fn same(actual: Rvalue, record: s::ValueKind) -> Option<bool> {
    match (actual, record) {
        (
            Rvalue::Assembly {
                instruction,
                arguments,
            },
            s::ValueKind::Assembly {
                instruction: ordinal,
                arguments: raw,
            },
        ) => {
            Some(instruction == ordinal && arguments.start == raw.start && arguments.end == raw.end)
        }
        (
            Rvalue::AssemblyOutput { effect, operand },
            s::ValueKind::AssemblyOutput {
                effect: raw,
                operand: ordinal,
            },
        ) => Some(effect.0 == raw && operand == ordinal),
        (Rvalue::Assembly { .. } | Rvalue::AssemblyOutput { .. }, _)
        | (_, s::ValueKind::Assembly { .. } | s::ValueKind::AssemblyOutput { .. }) => Some(false),
        _ => None,
    }
}
/// The body's payload, owned by the body's own origin; one step per row and
/// per template byte.
pub(super) fn payload(
    view: &SourceOriginal<'_>,
    body: &mut Body,
    work: &mut ImportedOriginals,
) -> Result<(), &'static str> {
    let Some(rows) = view.raw().assembly.as_deref() else {
        return Ok(());
    };
    if body.const_context {
        return Err(CONSTANT);
    }
    work.charge(
        rows.instructions
            .len()
            .saturating_add(rows.templates.len())
            .saturating_add(rows.pieces.len())
            .saturating_add(rows.operands.len()),
    )?;
    let mut data = Payload {
        source: Some(body.source),
        instructions: Vec::with_capacity(rows.instructions.len()),
        templates: Vec::with_capacity(rows.templates.len()),
        pieces: rows.pieces.iter().map(piece).collect(),
        operands: Vec::with_capacity(rows.operands.len()),
    };
    for row in &rows.instructions {
        data.instructions.push(Instruction {
            site: view.site(row.site, &mut work.steps)?,
            templates: list(row.templates),
            operands: list(row.operands),
            options: row.options,
        });
    }
    for row in &rows.templates {
        work.charge(row.text.len())?;
        data.templates.push(Template {
            text: String::from(&*row.text),
            pieces: list(row.pieces),
        });
    }
    for row in &rows.operands {
        data.operands.push(operand(view, row, &mut work.steps)?);
    }
    body.assembly = Some(Box::new(data));
    Ok(())
}
fn operand(
    view: &SourceOriginal<'_>,
    row: &s::AssemblyOperand,
    steps: &mut usize,
) -> Result<Operand, &'static str> {
    let class = match row.class {
        s::AssemblyClass::Immediate => OperandClass::Immediate,
        s::AssemblyClass::FunctionSymbol => OperandClass::FunctionSymbol,
        s::AssemblyClass::StaticSymbol(declaration) => {
            OperandClass::StaticSymbol(view.declaration(declaration, steps)?)
        }
        s::AssemblyClass::Label => OperandClass::Label,
        s::AssemblyClass::General => OperandClass::Register(Register::General),
        s::AssemblyClass::Vector => OperandClass::Register(Register::Xmm),
        s::AssemblyClass::Ymm => OperandClass::Register(Register::Ymm),
        s::AssemblyClass::Zmm => OperandClass::Register(Register::Zmm),
        s::AssemblyClass::Kreg => OperandClass::Register(Register::Kreg),
        s::AssemblyClass::ExplicitMask(number) => {
            OperandClass::Register(Register::ExplicitMask(number))
        }
        s::AssemblyClass::X87(number) => {
            OperandClass::Register(Register::Clobber(ClobberBank::X87, Some(number)))
        }
        s::AssemblyClass::Mmx(number) => {
            OperandClass::Register(Register::Clobber(ClobberBank::Mmx, Some(number)))
        }
        s::AssemblyClass::Tile(number) => {
            OperandClass::Register(Register::Clobber(ClobberBank::Tile, Some(number)))
        }
        s::AssemblyClass::Abcd => OperandClass::Register(Register::Abcd),
        s::AssemblyClass::Byte => OperandClass::Register(Register::Byte),
        s::AssemblyClass::Explicit { base, bytes, xmm } => {
            OperandClass::Register(Register::Explicit { base, bytes, xmm })
        }
    };
    Ok(Operand {
        class,
        input: row.input.map(ValueId),
        output: row
            .output
            .place()
            .map(|place| super::regional_records::place(view, place, steps))
            .transpose()?,
        ty: row.ty.map(|ty| view.ty(ty, steps)).transpose()?,
        late: row.late,
        discarded_output: row.output == s::AssemblyDestination::Discard,
    })
}
const fn piece(row: &s::AssemblyPiece) -> Piece {
    Piece {
        start: row.start,
        end: row.end,
        operand: row.operand,
        modifier: row.modifier,
    }
}
const fn list(range: crate::support::crates::generics::Range) -> List {
    List {
        start: range.start,
        end: range.end,
    }
}
/// The retained bytes of a rebuilt payload.
pub(super) fn allocation(record: &s::Original) -> usize {
    record.assembly.as_deref().map_or(0, |rows| {
        size_of::<Payload>()
            .saturating_add(size_of::<Instruction>() * rows.instructions.len())
            .saturating_add(size_of::<Template>() * rows.templates.len())
            .saturating_add(size_of::<Piece>() * rows.pieces.len())
            .saturating_add(size_of::<Operand>() * rows.operands.len())
            .saturating_add(
                rows.templates
                    .iter()
                    .map(|row| row.text.len())
                    .fold(0, usize::saturating_add),
            )
    })
}
/// A cached body keeps exactly the payload its original's columns rebuild.
pub(super) fn validate(
    view: &SourceOriginal<'_>,
    body: &Body,
    steps: &mut usize,
) -> Result<(), &'static str> {
    const CHANGED: &str = "source original changed its actual assembly payload";
    let (rows, data) = match (view.raw().assembly.as_deref(), body.assembly.as_deref()) {
        (None, None) => return Ok(()),
        (Some(rows), Some(data)) => (rows, data),
        _ => return Err(CHANGED),
    };
    if data.source != Some(body.source)
        || data.instructions.len() != rows.instructions.len()
        || data.templates.len() != rows.templates.len()
        || data.pieces.len() != rows.pieces.len()
        || data.operands.len() != rows.operands.len()
    {
        return Err(CHANGED);
    }
    for (actual, row) in data.instructions.iter().zip(&rows.instructions) {
        if actual.site != view.site(row.site, steps)?
            || actual.templates != list(row.templates)
            || actual.operands != list(row.operands)
            || actual.options != row.options
        {
            return Err(CHANGED);
        }
    }
    for (actual, row) in data.templates.iter().zip(&rows.templates) {
        *steps = steps.saturating_add(1).saturating_add(row.text.len());
        if actual.text != *row.text || actual.pieces != list(row.pieces) {
            return Err(CHANGED);
        }
    }
    for (actual, row) in data.pieces.iter().zip(&rows.pieces) {
        let expected = piece(row);
        if (actual.start, actual.end, actual.operand, actual.modifier)
            != (
                expected.start,
                expected.end,
                expected.operand,
                expected.modifier,
            )
        {
            return Err(CHANGED);
        }
    }
    for (actual, row) in data.operands.iter().zip(&rows.operands) {
        let expected = operand(view, row, steps)?;
        if actual.class != expected.class
            || actual.input != expected.input
            || actual.output != expected.output
            || actual.discarded_output != expected.discarded_output
            || actual.ty != expected.ty
            || actual.late != expected.late
        {
            return Err(CHANGED);
        }
    }
    *steps = steps.saturating_add(rows.instructions.len().saturating_add(rows.operands.len()));
    Ok(())
}
/// Re-prove layout-dependent register operands against the consumer's types
/// and the defining function's feature closure.
pub(super) fn check(
    facts: &Declarations,
    view: &SourceOriginal<'_>,
    body: &Body,
    work: &mut ImportedOriginals,
) -> Result<(), &'static str> {
    let Some(data) = body.assembly.as_deref() else {
        return Ok(());
    };
    work.charge(data.operands.len())?;
    let mut available = None;
    for operand in &data.operands {
        let OperandClass::Register(register) = operand.class else {
            continue;
        };
        check_pointer_width(facts, body, operand)?;
        if operand.ty.is_none() && operand.discarded_output && register != Register::Kreg {
            continue;
        }
        let register = register.class();
        if !matches!(
            register,
            Register::Xmm | Register::Ymm | Register::Zmm | Register::Kreg
        ) {
            continue;
        }
        let (baseline, imported) = match available {
            Some(features) => features,
            None => *available.insert((
                FeatureSet::target_baseline(|growth| work.charge(growth.work), |message| message)?,
                crate::sema::target_features::imported(facts, view.definition())?
                    .unwrap_or_default(),
            )),
        };
        let primitive = match operand.ty.and_then(|ty| facts.types.kind(ty)) {
            Some(crate::types::Kind::Primitive(primitive)) => Some(primitive),
            _ => None,
        };
        if register == Register::Kreg {
            let bytes = if operand.ty.is_none() {
                // An untyped generic mask allocation still needs the mask bank.
                2
            } else {
                primitive
                    .and_then(crate::body::assembly::profile::mask_bytes)
                    .ok_or(crate::support::initial_assembly::KREG)?
            };
            baseline.admit_imported_mask(imported, bytes)?;
            continue;
        }
        let ty = operand.ty.ok_or("source assembly operand lost its type")?;
        if !crate::body::assembly::profile::vector_scalar(&facts.types, ty) {
            match register {
                Register::Xmm => simd_operand(facts, ty),
                Register::Ymm => ymm_operand(facts, ty),
                Register::Zmm => zmm_operand(facts, ty),
                _ => Err("source assembly operand lost its checked register"),
            }?;
        }
        baseline.admit_imported_vector(imported, register)?;
    }
    Ok(())
}

fn check_pointer_width(
    facts: &Declarations,
    body: &Body,
    operand: &Operand,
) -> Result<(), &'static str> {
    for ty in operand.register_types(body) {
        if matches!(
            facts.types.kind(ty),
            Some(crate::types::Kind::Pointer { .. })
        ) && !crate::body::assembly::profile::thin_pointer(&facts.types, ty)
        {
            return Err("source assembly pointer operand requires a sized pointee");
        }
    }
    Ok(())
}
