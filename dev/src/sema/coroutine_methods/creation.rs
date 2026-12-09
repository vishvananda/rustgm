//! Authored constructor identity comes from its real typed source function/opaque owner.
use crate::{
    resolve::model::DefId,
    sema::model::Declarations,
    types::{Kind, TypeId, arguments::Argument, instance::Instance},
};

/// Source identity data only: checked originals, formation and generated bodies stay separate.
pub(crate) fn constructor_definition(
    facts: &Declarations,
    instance: Instance,
) -> Result<Option<DefId>, &'static str> {
    let Some(Kind::FunctionItem { item, .. }) = facts.types.kind(instance.ty()) else {
        return Ok(None);
    };
    let definition = DefId(item.0);
    Ok(facts.authored_async_family(definition)?.map(|_| definition))
}

/// A late constructor still needs the exact selected public binder. Its
/// opened lifetime arguments belong to the caller and cannot key the symbol.
pub(crate) fn constructor_signature(
    facts: &Declarations,
    instance: Instance,
    declared: TypeId,
    selected: TypeId,
) -> Result<bool, &'static str> {
    let Some(Kind::FunctionItem { arguments, .. }) = facts.types.kind(instance.ty()) else {
        return Err("future constructor lost its actual function item");
    };
    if arguments == crate::types::GenericArgs::EMPTY {
        return Ok(declared == selected);
    }
    // All selected generic inputs occur in the actual constructor's opaque
    // result. The instance result is structurally authenticated by formation
    // and is checked against its physical capture fields by the factory.
    let Some(Kind::Function { result, .. }) = facts.types.kind(selected) else {
        return Err("future constructor lost its actual selected signature");
    };
    let Some(Kind::Opaque(_, captures)) = facts.types.kind(result) else {
        return Err("future constructor lost its actual captured inputs");
    };
    let arguments = facts
        .types
        .arguments(arguments)
        .ok_or("future constructor lost its actual selected inputs")?;
    let captures = facts
        .types
        .arguments(captures)
        .ok_or("future constructor lost its actual captured inputs")?;
    facts.charge_caller_inputs(arguments.len().saturating_add(captures.len()), 0)?;
    Ok(captures.filter(|arg| !matches!(arg, Argument::Lifetime(region) if matches!(region.bound_parts(), Some((0, _))))).eq(arguments))
}
