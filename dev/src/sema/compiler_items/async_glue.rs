//! Compiler-owned async cleanup never executes the helper's written placeholder.
mod adrop_dispatch;
mod adrop_recipe;
mod adrop_sync;
mod adropclass;
mod demand;
mod recipes;
use super::Catalog;
use crate::{
    resolve::{expansion::Report, model::DefKind, package::Error},
    sema::model::{Declarations, Function},
    support::bindings::LangItem,
    types::{Kind, TypeId, arguments::Argument, callable::Convention},
};
#[cfg(test)]
use adrop_dispatch::selected as source_async_drop_member;
pub(crate) use adrop_recipe::{
    Choice as CleanupChoice, Method as CleanupMethod, OpenedChild as OpenedCleanupChild,
    Operation as CleanupOperation, Place as CleanupPlace, Plan as CleanupPlan,
    Recipe as CleanupRecipe, open_child as open_cleanup_child,
};
pub(in crate::sema) use adrop_sync::select as synchronize;
pub(crate) use adrop_sync::{SyncFallback, for_field as sync_cleanup_field};
pub(in crate::sema) use adropclass::{Cleanup, classify};
pub(crate) use demand::target as source_async_drop_glue;
pub(crate) use recipes::{Recipe, recipe};

/// Share the actual typed recipe across layout, dependency and generated-code
/// consumers. Ordinary Copy/Drop queries do not allocate this source ledger.
pub(crate) fn cleanup_plan(
    facts: &mut Declarations,
    target: TypeId,
) -> Result<std::sync::Arc<CleanupPlan>, Error> {
    use crate::support::retained::Growth;
    use std::sync::Arc;
    let error = Error::unlocated;
    let catalog = facts
        .source_bindings
        .as_deref()
        .ok_or("compiler async cleanup lost its actual catalog")
        .map_err(error)?;
    let plans = catalog.async_drop_plans().map_err(error)?;
    if let Some(plan) = plans.get(&target) {
        return Ok(Arc::clone(plan));
    }
    let growth = Growth::map::<TypeId, Arc<CleanupPlan>>(plans.len(), plans.capacity(), 1);
    facts
        .charge_caller_inputs(
            growth.work + 1,
            growth.bytes + size_of::<CleanupPlan>() + 2 * size_of::<usize>(),
        )
        .map_err(error)?;
    let operation = catalog.async_drop_operation();
    let plan = Arc::new(CleanupPlan::checked(facts, target, operation)?);
    facts
        .source_bindings
        .as_deref_mut()
        .ok_or("compiler async cleanup lost its actual catalog")
        .map_err(error)?
        .retain_async_drop_plan(target, Arc::clone(&plan))
        .map_err(error)?;
    Ok(plan)
}

/// Unused alternate helper declarations retain ordinary source validity. Exact
/// constructor/poll requirements belong to the selected generated operation.
pub(super) fn complete(
    report: &Report,
    facts: &Declarations,
    catalog: &Catalog,
) -> Result<Option<LangItem>, Error> {
    let Some(declaration) = catalog.language(LangItem::AsyncDropInPlace) else {
        return Ok(None);
    };
    let error = |message| Declarations::error(report, declaration.origin, message);
    crate::sema::header_attributes::charge_source_contract_query(facts, 2)?;
    catalog.require_provider_report(report).map_err(error)?;
    let actual = report
        .resolution
        .definitions
        .get(declaration.definition.0 as usize)
        .ok_or_else(|| error("async drop helper lost its declaration identity"))?;
    let header = facts
        .declaration_header(declaration.definition)
        .map_err(error)?
        .ok_or_else(|| error("async drop helper lacks its actual function header"))?;
    if declaration.parent.is_some()
        || actual.kind != DefKind::Function
        || actual.node != Some(declaration.origin)
        || header.declaration.source() != Some(declaration.origin)
    {
        return Err(error(
            "async drop helper changed its actual module declaration",
        ));
    }
    Ok(Some(LangItem::AsyncDropInPlace))
}

/// Deny eager publication before touching Prepared/CFG state. Matching names and
/// the empty authored body never authorize an ordinary implementation fallback.
pub(crate) fn require_runtime_body(
    report: &Report,
    facts: &Declarations,
    function: &Function,
) -> Result<(), Error> {
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return Ok(());
    };
    let Some(declaration) = catalog.language(LangItem::AsyncDropInPlace) else {
        return Ok(());
    };
    if declaration.definition != function.definition {
        return Ok(());
    }
    let error = |message| Declarations::error(report, function.node, message);
    catalog
        .validated_language(LangItem::AsyncDropInPlace)
        .map_err(error)?;
    complete(report, facts, catalog)?;
    if declaration.origin != function.node {
        return Err(error(
            "async drop helper body belongs to another source owner",
        ));
    }
    signature(report, facts, function)?;
    catalog
        .require_source_destructors_prepared()
        .map_err(error)?;
    catalog
        .require_async_destructor_registration()
        .map_err(error)?;
    Err(error(
        "compiler-owned async destruction requires generated future state and polling",
    ))
}

fn signature(report: &Report, facts: &Declarations, function: &Function) -> Result<(), Error> {
    let error = |message| Declarations::error(report, function.node, message);
    let Some(Kind::Function {
        bound_regions: 1,
        parameters,
        unsafe_: true,
        convention: Convention::RUST,
        ..
    }) = facts.types.kind(function.signature)
    else {
        return Err(error(
            "async drop helper requires its unsafe Rust borrow signature",
        ));
    };
    if facts.async_body_output(report, function)? != Some(TypeId::UNIT) {
        return Err(error(
            "async drop helper requires an actual async unit output",
        ));
    }
    let [parameter] = facts
        .generics
        .parameters
        .get(&function.definition)
        .map_or(&[][..], Vec::as_slice)
    else {
        return Err(error(
            "async drop helper requires its actual type parameter",
        ));
    };
    let Argument::Type(element) = parameter.argument else {
        return Err(error("async drop helper parameter must be a type"));
    };
    let [input] = facts
        .types
        .list(parameters)
        .ok_or_else(|| error("async drop helper lost its declared inputs"))?
    else {
        return Err(error(
            "async drop helper requires its actual unique reference",
        ));
    };
    if parameter.anonymous
        || parameter.default.is_some()
        || !matches!(facts.types.kind(element), Some(Kind::Parameter(_)))
        || !matches!(facts.types.kind(*input), Some(Kind::Reference {mutable: true, referent, region})
            if referent == element && region.bound_parts() == Some((0, 0)))
    {
        return Err(error(
            "async drop helper changed its actual &mut T contract",
        ));
    }
    Ok(())
}
