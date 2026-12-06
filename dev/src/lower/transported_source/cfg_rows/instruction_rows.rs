//! Version thirteen copies a body's inline assembly payload into its
//! original's cold columns, after the initial profile's preflight. No class,
//! feature or lowering decision is serialized: each consumer re-proves them.
use super::{Body, Context, Declarations, Stage, g, ir, s};
use crate::{
    body::assembly::{self, OperandClass},
    sema::bodies::assembly_values::compatible_tied_types,
    support::initial_assembly::{GENERAL, OUTPUT, XMM},
    syntax::{
        assembly::{ClobberBank, Register},
        ast::List,
    },
    types::{Kind, Primitive, TypeId},
};

/// The profile check runs before any local, projection or value row, so an
/// out-of-profile body's text never depends on the other rows of that body.
pub(super) fn preflight(
    stage: &mut Stage,
    facts: &Declarations,
    body: &Body,
) -> Result<(), &'static str> {
    visit_assembly_admission(stage, facts, body, |_, _, result| result)
}

pub(in crate::lower) fn visit_assembly_admission(
    stage: &mut Stage,
    facts: &Declarations,
    body: &Body,
    mut observe: impl FnMut(
        &mut Stage,
        &assembly::Instruction,
        Result<(), &'static str>,
    ) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let Some(data) = body.assembly.as_deref() else {
        return Ok(());
    };
    // The comment scan reads each template byte once.
    stage.charge(
        data.instructions
            .len()
            .saturating_add(data.operands.len())
            .saturating_add(data.pieces.len())
            .saturating_add(text_bytes(data)),
    )?;
    for instruction in &data.instructions {
        let result = if stage.declaration_policies() {
            use assembly::profile::{Profile, flags};
            flags(data, instruction, Profile::Transport, |operand| {
                transport_operand(facts, body, operand)
            })
        } else {
            assembly::profile::admit(data, instruction, |register, input| {
                let value = body
                    .values
                    .get(input.0 as usize)
                    .ok_or("assembly input lost its value")?;
                input_type(facts, register, value.ty)
            })
        };
        observe(stage, instruction, result)?;
    }
    Ok(())
}
fn transport_operand(
    facts: &Declarations,
    body: &Body,
    operand: &assembly::Operand,
) -> Result<(), &'static str> {
    if operand.class == OperandClass::Label {
        return if operand.ty.is_none()
            && operand.input.is_none()
            && operand.output.is_none()
            && !operand.discarded_output
            && !operand.late
        {
            Ok(())
        } else {
            Err("source assembly label operand carries a value")
        };
    }
    if operand.discarded_output && operand.input.is_none() && operand.ty.is_none() {
        return match operand.register()? {
            Register::General
            | Register::Byte
            | Register::Abcd
            | Register::Kreg
            | Register::Clobber(
                ClobberBank::X87 | ClobberBank::Mmx | ClobberBank::Tile,
                Some(0..=7),
            ) => Ok(()),
            Register::Explicit { base, bytes, xmm } => {
                crate::support::initial_assembly::fixed_register(base, bytes, xmm)
            }
            Register::ExplicitMask(number) => {
                crate::support::initial_assembly::fixed_mask(number, false)
            }
            _ => Err(OUTPUT),
        };
    }
    let ty = operand.ty.ok_or("source assembly operand lost its type")?;
    let kind = facts.types.kind(ty);
    let input = || operand.input.and_then(|id| body.values.get(id.0 as usize));
    let register = match operand.class {
        OperandClass::Register(register) => register,
        OperandClass::Immediate => {
            if matches!(kind, Some(Kind::Primitive(p)) if p.integer().is_some())
                && input().is_some_and(|value| {
                    matches!(
                        value.kind,
                        ir::Rvalue::Scalar(_)
                            | ir::Rvalue::InlineConstant(_)
                            | ir::Rvalue::InlineInstance(_)
                    )
                })
            {
                return Ok(());
            }
            return Err("source assembly const operand requires an actual integer constant");
        }
        OperandClass::FunctionSymbol => {
            if let (Some(Kind::FunctionItem { item, .. }), Some(value)) = (kind, input())
                && matches!(value.kind, ir::Rvalue::Function(definition) if definition.0 == item.0)
            {
                return Ok(());
            }
            return Err("source assembly sym operand requires its actual function item");
        }
        OperandClass::StaticSymbol(definition) => {
            if operand.input.is_none() && body.place_type(ir::Place::Static(definition)) == Some(ty)
            {
                return Ok(());
            }
            return Err("source assembly sym operand requires its actual static allocation");
        }
        OperandClass::Label => return operand.register().map(|_| ()),
    };
    check_register_type(facts, register, ty, operand.output.is_some())?;
    if let Some(place) = operand.output {
        let output = body
            .place_type(place)
            .ok_or("assembly output lost its place type")?;
        if output != ty {
            if operand.input.is_none() || !compatible_tied_types(&facts.types, ty, output) {
                return Err(crate::support::initial_assembly::TIED_TYPE);
            }
            check_register_type(facts, register, output, true)?;
        }
    }
    Ok(())
}

fn check_register_type(
    facts: &Declarations,
    register: Register,
    ty: TypeId,
    output: bool,
) -> Result<(), &'static str> {
    let width = assembly::profile::register_word_bytes(&facts.types, register, ty);
    match register {
        Register::General | Register::Byte | Register::Abcd if width.is_some() => Ok(()),
        Register::Explicit { base, bytes, xmm } => {
            crate::support::initial_assembly::fixed_register(base, bytes, xmm)?;
            if xmm {
                transport_vector(facts, register.class(), ty)
            } else if width == Some(bytes) {
                Ok(())
            } else {
                Err(crate::support::initial_assembly::FIXED_TYPE)
            }
        }
        Register::Xmm | Register::Ymm | Register::Zmm => transport_vector(facts, register, ty),
        Register::ExplicitMask(number) => {
            crate::support::initial_assembly::fixed_mask(number, true)?;
            input_type(facts, register, ty)
        }
        Register::Kreg => input_type(facts, register, ty),
        _ if output => Err(OUTPUT),
        _ => input_type(facts, register, ty),
    }
}
fn transport_vector(
    facts: &Declarations,
    register: Register,
    ty: TypeId,
) -> Result<(), &'static str> {
    if assembly::profile::vector_scalar(&facts.types, ty) {
        Ok(())
    } else {
        input_type(facts, register, ty)
    }
}
fn text_bytes(data: &assembly::Payload) -> usize {
    data.templates
        .iter()
        .map(|template| template.text.len())
        .fold(0_usize, usize::saturating_add)
}
/// A `reg` input is a thin raw pointer. Vector operands keep their actual
/// nominal type; semantic checking and each imported body prove its lanes,
/// width and target features.
fn input_type(facts: &Declarations, register: Register, ty: TypeId) -> Result<(), &'static str> {
    match (register, facts.types.kind(ty)) {
        (Register::General, Some(Kind::Pointer { pointee, .. })) => {
            match facts.types.kind(pointee) {
                Some(Kind::Slice(_) | Kind::Dynamic { .. } | Kind::Primitive(Primitive::Str))
                | None => Err(GENERAL),
                Some(_) => Ok(()),
            }
        }
        (Register::General, _) => Err(GENERAL),
        (Register::Xmm | Register::Ymm | Register::Zmm, Some(Kind::Adt(..))) => Ok(()),
        (Register::Kreg | Register::ExplicitMask(_), Some(Kind::Primitive(primitive)))
            if assembly::profile::mask_bytes(primitive).is_some() =>
        {
            Ok(())
        }
        (Register::Xmm, _) => Err(XMM),
        (register, _) => Err(assembly::profile::class(register).unwrap_or(GENERAL)),
    }
}
/// The value row of one assembly invocation; its columns are copied once.
pub(super) fn value(body: &Body, value: ir::Value) -> Result<s::ValueKind, &'static str> {
    if let ir::Rvalue::AssemblyOutput { effect, operand } = value.kind {
        assembly::output(body, effect, operand, value.ty)?;
        return Ok(s::ValueKind::AssemblyOutput {
            effect: effect.0,
            operand,
        });
    }
    let ir::Rvalue::Assembly {
        instruction,
        arguments,
    } = value.kind
    else {
        return Err("source assembly value changed its actual form");
    };
    Ok(s::ValueKind::Assembly {
        instruction,
        arguments: g::Range {
            start: arguments.start,
            end: arguments.end,
        },
    })
}
/// Copy the payload: sites, operand types and each recorded lexical unsafe
/// context. Templates are copied verbatim, charged per row and per byte.
pub(super) fn emit(
    stage: &mut Stage,
    facts: &mut Declarations,
    (body, context): (&Body, Context),
    raw: &mut s::Original,
    sites: &mut super::super::locations::Sites,
) -> Result<(), &'static str> {
    let Some(data) = body.assembly.as_deref() else {
        return Ok(());
    };
    dense(body, data.instructions.len())?;
    let bytes = text_bytes(data);
    stage.charge(
        data.instructions
            .len()
            .saturating_add(data.templates.len())
            .saturating_add(data.pieces.len())
            .saturating_add(data.operands.len())
            .saturating_add(bytes),
    )?;
    stage.reserve(
        size_of::<s::Assembly>()
            .saturating_add(size_of::<s::AssemblyInstruction>() * data.instructions.len())
            .saturating_add(size_of::<s::AssemblyTemplate>() * data.templates.len())
            .saturating_add(size_of::<s::AssemblyPiece>() * data.pieces.len())
            .saturating_add(size_of::<s::AssemblyOperand>() * data.operands.len())
            .saturating_add(bytes),
    )?;
    let mut rows = s::Assembly {
        instructions: Vec::with_capacity(data.instructions.len()),
        templates: Vec::with_capacity(data.templates.len()),
        pieces: Vec::with_capacity(data.pieces.len()),
        operands: Vec::with_capacity(data.operands.len()),
    };
    for instruction in &data.instructions {
        let node = body.syntax_site(instruction.site)?;
        let safety = facts
            .assembly_facts
            .as_deref()
            .and_then(|assembly| assembly.contexts.get(&node))
            .copied()
            .ok_or("source inline assembly lost its lexical unsafe context")?;
        rows.instructions.push(s::AssemblyInstruction {
            site: sites.body(stage, instruction.site)?,
            templates: range(instruction.templates),
            operands: range(instruction.operands),
            options: instruction.options,
            safety,
        });
    }
    for template in &data.templates {
        rows.templates.push(s::AssemblyTemplate {
            text: template.text.as_str().into(),
            pieces: range(template.pieces),
        });
    }
    rows.pieces
        .extend(data.pieces.iter().map(|piece| s::AssemblyPiece {
            start: piece.start,
            end: piece.end,
            operand: piece.operand,
            modifier: piece.modifier,
        }));
    for operand in &data.operands {
        rows.operands
            .push(operand_row(stage, facts, context, operand)?);
    }
    raw.assembly = Some(Box::new(rows));
    Ok(())
}
fn operand_row(
    stage: &mut Stage,
    facts: &mut Declarations,
    context: Context,
    operand: &assembly::Operand,
) -> Result<s::AssemblyOperand, &'static str> {
    let class = match operand.class {
        OperandClass::Immediate => s::AssemblyClass::Immediate,
        OperandClass::FunctionSymbol => s::AssemblyClass::FunctionSymbol,
        OperandClass::StaticSymbol(definition) => {
            s::AssemblyClass::StaticSymbol(stage.static_declaration(definition)?)
        }
        OperandClass::Label => s::AssemblyClass::Label,
        OperandClass::Register(register) => match register {
            Register::General => s::AssemblyClass::General,
            Register::Byte => s::AssemblyClass::Byte,
            Register::Xmm => s::AssemblyClass::Vector,
            Register::Ymm => s::AssemblyClass::Ymm,
            Register::Zmm => s::AssemblyClass::Zmm,
            Register::Kreg => s::AssemblyClass::Kreg,
            Register::Explicit { base, bytes, xmm } => {
                s::AssemblyClass::Explicit { base, bytes, xmm }
            }
            Register::ExplicitMask(number) => s::AssemblyClass::ExplicitMask(number),
            Register::Clobber(ClobberBank::X87, Some(number)) => s::AssemblyClass::X87(number),
            Register::Clobber(ClobberBank::Mmx, Some(number)) => s::AssemblyClass::Mmx(number),
            Register::Clobber(ClobberBank::Tile, Some(number)) => s::AssemblyClass::Tile(number),
            Register::Clobber(..) => return Err(crate::support::initial_assembly::EXPLICIT),
            Register::Abcd => s::AssemblyClass::Abcd,
        },
    };
    let ty = operand
        .ty
        .map(|ty| {
            stage.prepare_type_arena(facts, ty)?;
            stage.ty(facts, ty, context)
        })
        .transpose()?;
    Ok(s::AssemblyOperand {
        class,
        input: operand.input.map(|value| value.0),
        output: if let Some(place) = operand.output {
            s::AssemblyDestination::Place(super::place(stage, place)?)
        } else if operand.discarded_output {
            s::AssemblyDestination::Discard
        } else {
            s::AssemblyDestination::None
        },
        ty,
        late: operand.late,
    })
}
/// Instructions follow their values densely, as the builder pushes them.
fn dense(body: &Body, count: usize) -> Result<(), &'static str> {
    let mut next = 0_usize;
    for value in &body.values {
        if let ir::Rvalue::Assembly { instruction, .. } = value.kind {
            if instruction as usize != next {
                return Err("source assembly payload leaves its value order");
            }
            next = next.saturating_add(1);
        }
    }
    if next == count {
        Ok(())
    } else {
        Err("source assembly payload leaves its value order")
    }
}
const fn range(list: List) -> g::Range {
    g::Range {
        start: list.start,
        end: list.end,
    }
}

#[cfg(test)]
#[path = "../../../../tests/invariants/register_rows.rs"]
mod tests;
