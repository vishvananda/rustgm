//! The ordinary move profile retains complete CFG, cleanup and owned-value rows.
use super::{
    BodyRef, DeclarationRef, Input, Writer, allocation_columns as allocations,
    cfg_columns as storage, crates, g, id, index_write, invoked_rows, ir_nodes, s, write,
    write_copy,
};

/// Encoder generations, each a superset of the previous one's row vocabulary.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Generation {
    Ordinary,
    Safety,
    Nominals,
    Branches,
    Bodies,
    BodyPolicies,
}
const PRECISE_LIVE_DROPS: u8 = 1 << 7;
pub(super) fn original_write(out: &mut Writer, row: &s::Original) -> Result<(), &'static str> {
    original_profile(out, row, Generation::Ordinary)
}
pub(super) fn safety_write(out: &mut Writer, row: &s::Original) -> Result<(), &'static str> {
    original_profile(out, row, Generation::Safety)
}
pub(super) fn nominal_write(out: &mut Writer, row: &s::Original) -> Result<(), &'static str> {
    original_profile(out, row, Generation::Nominals)
}
pub(super) fn branch_write(out: &mut Writer, row: &s::Original) -> Result<(), &'static str> {
    original_profile(out, row, Generation::Branches)
}
pub(super) fn body_write(out: &mut Writer, row: &s::Original) -> Result<(), &'static str> {
    original_profile(out, row, Generation::Bodies)
}
pub(super) fn body_policy_write(out: &mut Writer, row: &s::Original) -> Result<(), &'static str> {
    original_profile(out, row, Generation::BodyPolicies)
}
fn original_profile(
    out: &mut Writer,
    row: &s::Original,
    generation: Generation,
) -> Result<(), &'static str> {
    let safety = generation >= Generation::Safety;
    let nominals = generation >= Generation::Nominals;
    let bodies = generation >= Generation::Bodies;
    for value in [row.body.0, row.declaration.0, row.result.0, row.sites] {
        id(out, value)?;
    }
    out.u8(context_write(row, generation)?)?;
    write(out, &row.variables, allocations::owned_write)?;
    if bodies {
        write(out, &row.locals, storage::body_local_write)?;
    } else {
        write(out, &row.locals, storage::local_write)?;
    }
    write(out, &row.parameter_bindings, storage::parameter_write)?;
    if bodies {
        write(out, &row.projections, ir_nodes::projection_write)?;
        write(out, &row.values, ir_nodes::value_write)?;
        write(out, &row.statements, ir_nodes::statement_write)?;
        write(out, &row.blocks, ir_nodes::block_write)?;
    } else {
        if nominals {
            write(out, &row.projections, allocations::nominal_projection_write)?;
        } else {
            write(out, &row.projections, allocations::projection_write)?;
        }
        write(out, &row.values, value_write)?;
        write(out, &row.statements, statement_write)?;
        if generation == Generation::Branches {
            write(out, &row.blocks, storage::branch_block_write)?;
        } else {
            write(out, &row.blocks, storage::block_write)?;
        }
    }
    write(out, &row.scopes, storage::scope_write)?;
    write(out, &row.exits, storage::exit_write)?;
    write(out, &row.temporaries, storage::temporary_write)?;
    out.u8(u8::from(row.owned.is_some()))?;
    if let Some(owned) = &row.owned {
        write(out, &owned.created, storage::temporary_write)?;
        write(out, &owned.returned, release_write)?;
    }
    write_copy(out, &row.arguments, index_write)?;
    write_copy(out, &row.openings, super::recipe_columns::root_region_write)?;
    if safety {
        write(out, &row.calls, invoked_rows::safety_write)?;
    } else {
        write(out, &row.calls, invoked_rows::write)?;
    }
    // Version thirteen's guard columns follow the calls exactly when a
    // statement starts a guard; presence is never read from trailing bytes.
    match (&row.guards, starts_guard(&row.statements)) {
        (None, false) => {}
        (Some(guards), true) if bodies => {
            write(out, &guards.rows, guard_write)?;
            write_copy(out, &guards.places, ir_nodes::place_write)?;
        }
        (Some(_), true) => {
            return Err("source guard facts require the version-thirteen body IR profile");
        }
        _ => return Err("source guard columns differ from the guards its body starts"),
    }
    // Text literals follow exactly when a value is text, in value order.
    match (&row.texts, has_text(&row.values)) {
        (None, false) => {}
        (Some(texts), true) if bodies => {
            write(out, &texts.rows, |out, bytes| {
                out.u32(bytes.len())?;
                out.bytes(bytes)
            })?;
        }
        (Some(_), true) => {
            return Err("source text literals require the version-thirteen body IR profile");
        }
        _ => return Err("source text columns differ from the text values of its body"),
    }
    // Assembly columns follow exactly when a value is assembly.
    match (&row.assembly, has_assembly(&row.values)) {
        (None, false) => Ok(()),
        (Some(assembly), true) if bodies => super::instruction_columns::assembly_write(
            out,
            assembly,
            generation == Generation::BodyPolicies,
        ),
        (Some(_), true) => {
            Err("source inline assembly requires the version-thirteen body IR profile")
        }
        _ => Err("source assembly columns differ from the assembly values of its body"),
    }
}
fn context_write(row: &s::Original, generation: Generation) -> Result<u8, &'static str> {
    let context = match row.context {
        s::CallContext::Runtime => 0,
        s::CallContext::ConstDefinition => 1,
        s::CallContext::ClosedConst => 2,
    };
    if !row.precise_live_drops {
        return Ok(context);
    }
    if generation != Generation::BodyPolicies || context == 0 {
        return Err("precise live-drop policy requires a version-fourteen const original");
    }
    Ok(context | PRECISE_LIVE_DROPS)
}
fn has_text(values: &[s::Value]) -> bool {
    values.iter().any(|value| {
        matches!(
            value.kind,
            s::ValueKind::Text(_) | s::ValueKind::TextEquals { .. }
        )
    })
}
fn has_assembly(values: &[s::Value]) -> bool {
    values
        .iter()
        .any(|value| matches!(value.kind, s::ValueKind::Assembly { .. }))
}
/// Each literal is charged one atom per byte, outside the name budget.
pub(super) fn text_read(read: &mut Input<'_, '_>) -> Result<Box<str>, &'static str> {
    let length = read.reader.count(crates::MAX_COMPONENTS, 1)?;
    read.reader.atoms(length)?;
    read.reserve(length)?;
    std::str::from_utf8(read.reader.bytes(length)?)
        .map(Box::from)
        .map_err(|_| "source text literal is not UTF-8")
}
fn literal_bytes_read(read: &mut Input<'_, '_>) -> Result<Box<[u8]>, &'static str> {
    let length = read.reader.count(crates::MAX_COMPONENTS, 1)?;
    read.reader.atoms(length)?;
    read.reserve(length)?;
    let bytes = read.reader.bytes(length)?;
    if !read.profile.declaration_policies() && std::str::from_utf8(bytes).is_err() {
        return Err("source text literal is not UTF-8");
    }
    Ok(Box::from(bytes))
}
fn starts_guard(statements: &[s::Statement]) -> bool {
    statements
        .iter()
        .any(|statement| matches!(statement.action, s::Action::GuardStart(_)))
}
fn guard_write(out: &mut Writer, row: &s::Guard) -> Result<(), &'static str> {
    super::range(out, row.tested)?;
    super::range(out, row.views)
}
fn guard_read(read: &mut Input<'_, '_>) -> Result<s::Guard, &'static str> {
    Ok(s::Guard {
        tested: read.range()?,
        views: read.range()?,
    })
}
pub(super) fn original_read(read: &mut Input<'_, '_>) -> Result<s::Original, &'static str> {
    let body = BodyRef(read.id()?);
    let declaration = DeclarationRef(read.id()?);
    let result = g::TypeRef(read.id()?);
    let sites = read.id()?;
    let (context, precise_live_drops) = context_read(read)?;
    let variables = read.regional_list(crates::MAX_COMPONENTS, 6, allocations::owned_read)?;
    let locals = read.list(crates::MAX_COMPONENTS, 16, storage::local_read)?;
    let parameter_bindings = read.list(crates::MAX_COMPONENTS, 12, storage::parameter_read)?;
    let (projections, values, statements, blocks) = if read.profile.body_nodes() {
        (
            read.regional_list(crates::MAX_COMPONENTS, 11, ir_nodes::projection_read)?,
            read.list(crates::MAX_COMPONENTS, 6, ir_nodes::value_read)?,
            read.list(crates::MAX_COMPONENTS, 6, ir_nodes::statement_read)?,
            read.list(crates::MAX_COMPONENTS, 14, ir_nodes::block_read)?,
        )
    } else {
        (
            read.regional_list(crates::MAX_COMPONENTS, 14, allocations::projection_read)?,
            read.list(crates::MAX_COMPONENTS, 5, value_read)?,
            read.list(crates::MAX_COMPONENTS, 9, statement_read)?,
            read.list(crates::MAX_COMPONENTS, 13, storage::block_read)?,
        )
    };
    let scopes = read.list(crates::MAX_COMPONENTS, 6, storage::scope_read)?;
    let exits = read.list(crates::MAX_COMPONENTS, 15, storage::exit_read)?;
    let temporaries = read.list(crates::MAX_COMPONENTS, 21, storage::temporary_read)?;
    let owned = if read.boolean()? {
        Some(s::OwnedValues {
            created: read.list(crates::MAX_COMPONENTS, 21, storage::temporary_read)?,
            returned: read.list(crates::MAX_COMPONENTS, 17, release_read)?,
        })
    } else {
        None
    };
    let arguments = read.call_list(crates::MAX_COMPONENTS, 4, Input::id)?;
    let openings = read.regional_list(
        crates::MAX_COMPONENTS,
        4,
        super::recipe_columns::root_region_read,
    )?;
    let calls = read.call_list(crates::MAX_COMPONENTS, 19, invoked_rows::read)?;
    let guards = if read.profile.body_nodes() && starts_guard(&statements) {
        Some(Box::new(s::Guards {
            rows: read.list(crates::MAX_COMPONENTS, 16, guard_read)?,
            places: read.list(crates::MAX_COMPONENTS, 5, ir_nodes::place_read)?,
        }))
    } else {
        None
    };
    let texts = if read.profile.body_nodes() && has_text(&values) {
        Some(Box::new(s::Texts {
            rows: read.list(crates::MAX_COMPONENTS, 4, literal_bytes_read)?,
        }))
    } else {
        None
    };
    let assembly = if read.profile.body_nodes() && has_assembly(&values) {
        Some(Box::new(super::instruction_columns::assembly_read(read)?))
    } else {
        None
    };
    Ok(s::Original {
        body,
        declaration,
        result,
        sites,
        context,
        precise_live_drops,
        variables,
        locals,
        parameter_bindings,
        projections,
        values,
        statements,
        blocks,
        scopes,
        exits,
        temporaries,
        owned,
        arguments,
        openings,
        calls,
        guards,
        texts,
        assembly,
    })
}
fn context_read(read: &mut Input<'_, '_>) -> Result<(s::CallContext, bool), &'static str> {
    let flags = read.reader.u8()?;
    let precise = flags & PRECISE_LIVE_DROPS != 0;
    let tag = flags & !PRECISE_LIVE_DROPS;
    if precise && (!read.profile.declaration_policies() || tag == 0) {
        return Err("precise live-drop policy requires a version-fourteen const original");
    }
    let context = match tag {
        0 => s::CallContext::Runtime,
        1 if read.profile.unconditional_callables() => s::CallContext::ConstDefinition,
        2 if read.profile.declaration_policies() => s::CallContext::ClosedConst,
        _ => {
            read.require_provided("source defining context requires a wider source profile")?;
            match tag {
                1 => s::CallContext::ConstDefinition,
                2 => s::CallContext::ClosedConst,
                _ => return Err("unknown source defining call context"),
            }
        }
    };
    Ok((context, precise))
}
pub(super) fn place_write(out: &mut Writer, place: s::Place) -> Result<(), &'static str> {
    let (tag, index) = match place {
        s::Place::Local(index) => (0, index),
        s::Place::Projection(index) => (1, index),
        s::Place::Temporary(index) => (2, index),
        s::Place::Static(declaration) => (3, declaration.0),
    };
    out.u8(tag)?;
    id(out, index)
}
pub(super) fn place_read(read: &mut Input<'_, '_>) -> Result<s::Place, &'static str> {
    match read.reader.u8()? {
        0 => Ok(s::Place::Local(read.id()?)),
        1 => {
            read.require_regional("source projection requires a wider source profile")?;
            Ok(s::Place::Projection(read.id()?))
        }
        2 if read.profile.conversion_roles() => Ok(s::Place::Temporary(read.id()?)),
        3 if read.profile.declaration_policies() => {
            Ok(s::Place::Static(DeclarationRef(read.id()?)))
        }
        _ => Err("source projection requires a wider source profile"),
    }
}
fn value_write(out: &mut Writer, row: &s::Value) -> Result<(), &'static str> {
    id(out, row.ty.0)?;
    match row.kind {
        s::ValueKind::Aggregate { fields } => {
            out.u8(8)?;
            super::range(out, fields)
        }
        s::ValueKind::Unit => out.u8(0),
        s::ValueKind::Scalar(bits) => {
            out.u8(6)?;
            out.bytes(&bits)
        }
        s::ValueKind::Read(place) => {
            out.u8(1)?;
            place_write(out, place)
        }
        s::ValueKind::Constrain(value) => {
            out.u8(2)?;
            id(out, value)
        }
        s::ValueKind::ScalarCast(value) => {
            out.u8(7)?;
            id(out, value)
        }
        s::ValueKind::PointerCast(_) => {
            Err("source pointer casts require the version-fourteen body IR profile")
        }
        s::ValueKind::Borrow(place) => {
            out.u8(3)?;
            place_write(out, place)
        }
        s::ValueKind::Function(application) => {
            out.u8(4)?;
            id(out, application.0)
        }
        s::ValueKind::Binary { .. } => {
            Err("source Binary operations require the version-thirteen body IR profile")
        }
        s::ValueKind::TwoPhaseBorrow(_) => {
            Err("source two-phase borrows require the version-thirteen body IR profile")
        }
        s::ValueKind::Invoke { .. } => {
            Err("source call operators require the version-thirteen body IR profile")
        }
        s::ValueKind::VariantAggregate { .. }
        | s::ValueKind::IsVariant { .. }
        | s::ValueKind::EnumCast(_) => {
            Err("source enum operations require the version-thirteen body IR profile")
        }
        s::ValueKind::Text(_) => {
            Err("source text literals require the version-thirteen body IR profile")
        }
        s::ValueKind::Reify(_) => {
            Err("source function reification requires the version-thirteen body IR profile")
        }
        s::ValueKind::PointerCall { .. } => {
            Err("source pointer call requires the version-thirteen body IR profile")
        }
        s::ValueKind::Assembly { .. } => {
            Err("source inline assembly requires the version-thirteen body IR profile")
        }
        s::ValueKind::Constant(_) => {
            Err("source constant read requires the version-thirteen body IR profile")
        }
        s::ValueKind::AssociatedConstant { .. } => {
            Err("source associated constant reads require the version-fourteen declaration profile")
        }
        s::ValueKind::ConstArgument(_) => {
            Err("source const argument reads require the version-fourteen declaration profile")
        }
        s::ValueKind::Await { .. } => {
            Err("source await requires the version-sixteen generated body profile")
        }
        s::ValueKind::Resumable { .. } => {
            Err("source resumable construction requires the version-sixteen generated body profile")
        }
        s::ValueKind::Yield { .. } => {
            Err("source yield requires the version-sixteen generated body profile")
        }
        s::ValueKind::AssemblyOutput { .. }
        | s::ValueKind::Unary { .. }
        | s::ValueKind::Address(_)
        | s::ValueKind::Length(_)
        | s::ValueKind::Validate(_)
        | s::ValueKind::TextEquals { .. }
        | s::ValueKind::Union { .. }
        | s::ValueKind::Repeat { .. }
        | s::ValueKind::DirectEnumCast(_)
        | s::ValueKind::AddressCast { .. }
        | s::ValueKind::UniqueBorrow(_)
        | s::ValueKind::Unsize { .. }
        | s::ValueKind::InlineConstant(_) => {
            Err("source extended value operations require the version-fourteen body IR profile")
        }
        s::ValueKind::Call {
            signature,
            callee,
            arguments,
        } => {
            out.u8(5)?;
            id(out, signature.0)?;
            id(out, callee)?;
            super::range(out, arguments)
        }
    }
}
fn value_read(read: &mut Input<'_, '_>) -> Result<s::Value, &'static str> {
    let ty = g::TypeRef(read.id()?);
    let kind = match read.reader.u8()? {
        0 => s::ValueKind::Unit,
        8 if read.profile.nominals() => s::ValueKind::Aggregate {
            fields: read.range()?,
        },
        6 => {
            if !read.profile.feature_predicates() {
                return Err("source scalar operation requires its explicit v4 ordinary profile");
            }
            s::ValueKind::Scalar(read.reader.u128()?.to_le_bytes())
        }
        1 => s::ValueKind::Read(place_read(read)?),
        2 => s::ValueKind::Constrain(read.id()?),
        7 if read.profile.conversion_roles() => s::ValueKind::ScalarCast(read.id()?),
        3 => {
            read.require_regional("unknown source ordinary value operation")?;
            s::ValueKind::Borrow(place_read(read)?)
        }
        tag @ (4 | 5) => {
            read.require_calls("unknown source ordinary value operation")?;
            match tag {
                4 => s::ValueKind::Function(s::FunctionApplicationRef(read.id()?)),
                _ => s::ValueKind::Call {
                    signature: g::TypeRef(read.id()?),
                    callee: read.id()?,
                    arguments: read.range()?,
                },
            }
        }
        _ => return Err("unknown source ordinary value operation"),
    };
    Ok(s::Value { ty, kind })
}
fn statement_write(out: &mut Writer, row: &s::Statement) -> Result<(), &'static str> {
    id(out, row.site)?;
    match row.action {
        s::Action::StorageLive(local) => {
            out.u8(0)?;
            id(out, local)
        }
        s::Action::StorageDead(local) => {
            out.u8(1)?;
            id(out, local)
        }
        s::Action::StorageEnd { first, last } => {
            out.u8(2)?;
            id(out, first)?;
            id(out, last)
        }
        s::Action::Evaluate(value) => {
            out.u8(3)?;
            id(out, value)
        }
        s::Action::Store { place, value } => {
            out.u8(4)?;
            place_write(out, place)?;
            id(out, value)
        }
        s::Action::CheckInitialized(place) => {
            out.u8(5)?;
            place_write(out, place)
        }
        s::Action::Mention(place) => {
            out.u8(6)?;
            place_write(out, place)
        }
        s::Action::Project(projection) => {
            out.u8(7)?;
            id(out, projection)
        }
        s::Action::GuardStart(_)
        | s::Action::GuardUse(_)
        | s::Action::BindView { .. }
        | s::Action::Select { .. } => {
            Err("source guard facts require the version-thirteen body IR profile")
        }
    }
}
fn statement_read(read: &mut Input<'_, '_>) -> Result<s::Statement, &'static str> {
    let site = read.id()?;
    let action = match read.reader.u8()? {
        0 => s::Action::StorageLive(read.id()?),
        1 => s::Action::StorageDead(read.id()?),
        2 => s::Action::StorageEnd {
            first: read.id()?,
            last: read.id()?,
        },
        3 => s::Action::Evaluate(read.id()?),
        4 => s::Action::Store {
            place: place_read(read)?,
            value: read.id()?,
        },
        5 => s::Action::CheckInitialized(place_read(read)?),
        6 => s::Action::Mention(place_read(read)?),
        7 => {
            read.require_regional("unknown source ordinary statement operation")?;
            s::Action::Project(read.id()?)
        }
        _ => return Err("unknown source ordinary statement operation"),
    };
    Ok(s::Statement { site, action })
}
fn release_write(out: &mut Writer, row: &s::Release) -> Result<(), &'static str> {
    id(out, row.value)?;
    storage::location_write(out, row.location)?;
    id(out, row.exits_before)
}
fn release_read(read: &mut Input<'_, '_>) -> Result<s::Release, &'static str> {
    Ok(s::Release {
        value: read.id()?,
        location: storage::location_read(read)?,
        exits_before: read.id()?,
    })
}

#[cfg(test)]
#[path = "../../../../../tests/invariants/cast_columns.rs"]
mod tests;
