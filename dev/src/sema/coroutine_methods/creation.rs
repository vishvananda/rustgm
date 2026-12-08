//! Authored constructor identity comes from its real typed source function/opaque owner.
use crate::{
    resolve::model::DefId,
    sema::model::Declarations,
    types::{Kind, instance::Instance},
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
