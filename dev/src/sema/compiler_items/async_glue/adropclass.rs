//! Classify concrete dropees without following non-owning references.
use crate::{
    sema::model::Declarations,
    support::hash::HashSet,
    types::{Kind, TypeId, aggregate::FieldDestruction, destruction::NeedsDrop},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::sema) enum Cleanup {
    None,
    Synchronous,
    Asynchronous,
}

pub(in crate::sema) fn classify(
    facts: &mut Declarations,
    target: TypeId,
) -> Result<Cleanup, &'static str> {
    if has_async_owner(facts, target)? {
        return Ok(Cleanup::Asynchronous);
    }
    let methods = facts.destructors.implementations();
    facts.charge_caller_inputs(methods.len(), methods.len().saturating_mul(32))?;
    let mut needs = NeedsDrop::sparse_ordinary(methods.iter().map(|method| method.item));
    if needs.demand(&facts.types, &facts.aggregates, target)? {
        Ok(Cleanup::Synchronous)
    } else {
        Ok(Cleanup::None)
    }
}

fn has_async_owner(facts: &mut Declarations, target: TypeId) -> Result<bool, &'static str> {
    let mut work = Vec::new();
    let mut seen = HashSet::default();
    push(facts, &mut work, &[target])?;
    while let Some(ty) = work.pop() {
        let ty = facts.types.storage_head(ty)?;
        facts.charge_caller_inputs(1, 8 * size_of::<TypeId>())?;
        if !seen.insert(ty) {
            continue;
        }
        match facts
            .types
            .kind(ty)
            .ok_or("invalid async cleanup target type")?
        {
            Kind::Future { .. } | Kind::Dynamic { .. } => return Ok(true),
            Kind::Closure { environment, .. } => push(facts, &mut work, &[environment])?,
            Kind::Tuple(fields) => field_list(facts, &mut work, fields)?,
            Kind::Array { element, length } if length != 0 => {
                push(facts, &mut work, &[element])?;
            }
            Kind::Slice(element) | Kind::Pattern { base: element, .. } => {
                push(facts, &mut work, &[element])?;
            }
            Kind::Adt(item, _) => {
                let destruction = facts
                    .aggregates
                    .destruction(item)
                    .ok_or("async cleanup lost its actual nominal destruction policy")?;
                if destruction == FieldDestruction::Never {
                    continue;
                }
                if facts.destructors.async_item(item).is_some() {
                    return Ok(true);
                }
                if let Some(owned) = facts.aggregates.box_content(&facts.types, ty)? {
                    push(facts, &mut work, &[owned])?;
                }
                if destruction == FieldDestruction::Fields {
                    facts.aggregates.prepare(&mut facts.types, ty)?;
                    for variant in facts.aggregates.shape(&facts.types, ty)?.variants() {
                        field_list(facts, &mut work, variant.fields)?;
                    }
                }
            }
            Kind::Parameter(_) | Kind::Projection(_) | Kind::ArrayTerm { .. } => {
                return Err("async cleanup requires a normalized concrete ownership shape");
            }
            _ => {}
        }
    }
    Ok(false)
}

fn field_list(
    facts: &Declarations,
    work: &mut Vec<TypeId>,
    fields: crate::types::ListId,
) -> Result<(), &'static str> {
    let fields = facts
        .types
        .list(fields)
        .ok_or("async cleanup lost owned field types")?;
    push(facts, work, fields)
}

fn push(
    facts: &Declarations,
    work: &mut Vec<TypeId>,
    input: &[TypeId],
) -> Result<(), &'static str> {
    let growth = crate::support::retained::Growth::vector::<TypeId>(
        work.len(),
        work.capacity(),
        input.len(),
    );
    facts.charge_caller_inputs(input.len().saturating_add(growth.work), growth.bytes)?;
    work.extend_from_slice(input);
    Ok(())
}
