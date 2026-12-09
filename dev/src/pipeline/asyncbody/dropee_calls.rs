//! Native cleanup uses exactly the child constructors, Pin types and slots
//! selected by storage preparation, even when siblings share their nominal type.
use crate::{
    sema::{
        compiler_items::{
            AsyncCleanupMethod, AsyncCleanupOperation, OpenedAsyncCleanupChild,
            compiler_cleanup_plan, open_async_cleanup_child,
        },
        coroutine_methods::FutureMethod,
        model::Declarations,
    },
    support::hash::HashMap,
    types::{Kind, TypeId},
};

pub(super) fn prepare(facts: &mut Declarations, future: TypeId) -> Result<(), String> {
    let (region, dropee) = facts
        .compiler_drop_application(future)?
        .ok_or("generated cleanup lost its actual dropee and borrow")?;
    let plan = compiler_cleanup_plan(facts, dropee).map_err(|error| error.to_string())?;
    let children = facts.types.compiler_cleanup_children(future)?;
    facts.charge_caller_inputs(children.len(), children.len().saturating_mul(64))?;
    let storage = children.to_vec();
    let mut slots = storage.iter().copied();
    let mut opened = HashMap::default();
    plan.for_each_operation(facts, |facts, path, operation| {
        let AsyncCleanupOperation::Method(AsyncCleanupMethod::Asynchronous(method)) = operation
        else {
            return Ok(());
        };
        let pointee = path.last().map_or(dropee, |&(_, ty)| ty);
        let constructor = if let Some(&selected) = opened.get(&method) {
            selected
        } else {
            let constructor = open_async_cleanup_child(facts, method, region)?;
            facts
                .aggregates
                .prepare(&mut facts.types, constructor.pin)?;
            FutureMethod::compiler_child(facts, constructor.future)?;
            opened.insert(method, constructor);
            constructor
        };
        check_constructor(facts, &constructor, pointee)?;
        if slots.next() != Some(constructor.future) {
            return Err("generated cleanup changed the actual child at this frame coordinate");
        }
        Ok(())
    })?;
    if slots.next().is_some() {
        return Err("generated cleanup did not account for every sealed child coordinate".into());
    }
    Ok(())
}

fn check_constructor(
    facts: &Declarations,
    child: &OpenedAsyncCleanupChild,
    pointee: TypeId,
) -> Result<(), &'static str> {
    let Some(Kind::Function {
        parameters,
        result,
        bound_regions: 0,
        ..
    }) = facts.types.kind(child.signature)
    else {
        return Err("generated cleanup child lost its opened constructor");
    };
    if result != child.opaque
        || facts.types.list(parameters) != Some(&[child.pin])
        || !matches!(facts.types.kind(child.reference),
            Some(Kind::Reference { mutable: true, referent, .. }) if referent == pointee)
    {
        return Err("generated cleanup constructor changed its actual owning field or Pin");
    }
    Ok(())
}
