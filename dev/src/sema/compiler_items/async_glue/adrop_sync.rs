//! A synchronous fallback calls the actual core drop glue on the same borrow.
use crate::{
    resolve::model::DefId,
    sema::model::Declarations,
    support::bindings::LangItem,
    types::{
        ItemId, Kind, RegionId, TypeId, arguments::Argument, callable::Convention,
        substitute::Bound,
    },
};

#[derive(Clone, Copy)]
pub(crate) struct SyncFallback {
    pub member: DefId,
    pub callable: TypeId,
    pub signature: TypeId,
}

pub(in crate::sema) fn select(
    facts: &mut Declarations,
    owner: DefId,
    helper: TypeId,
) -> Result<Option<SyncFallback>, &'static str> {
    let [target] = facts
        .generics
        .parameters
        .get(&owner)
        .map_or(&[][..], Vec::as_slice)
    else {
        return Err("async cleanup changed its actual source target");
    };
    let Argument::Type(target) = target.argument else {
        return Err("async cleanup changed the kind of its selected argument");
    };
    let target = Argument::Type(target);
    let Some(Kind::Function {
        parameters,
        bound_regions: 1,
        ..
    }) = facts.types.kind(helper)
    else {
        return Err("async cleanup lost its actual unique input binder");
    };
    let Some((member, callable, selected)) = specialization(facts, target)? else {
        return Ok(None);
    };
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    let signature = types.intern_observed::<true>(
        Kind::Function {
            parameters,
            result: TypeId::UNIT,
            unsafe_: true,
            bound_regions: 0,
            convention: Convention::RUST,
        },
        &pay,
    )?;
    if !crate::types::callable::late_result::signature_opening(types, selected, signature, &pay)? {
        return Err("synchronous cleanup changes the async helper's checked unique borrow");
    }
    Ok(Some(SyncFallback {
        member,
        callable,
        signature,
    }))
}

/// Open an actual ordinary drop-glue call for one concrete field, not the
/// entire composite containing an asynchronous destructor.
pub(crate) fn for_field(
    facts: &mut Declarations,
    target: TypeId,
    region: RegionId,
) -> Result<SyncFallback, &'static str> {
    let (member, callable, selected) = specialization(facts, Argument::Type(target))?
        .ok_or("compiler cleanup requires its actual source drop glue")?;
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    pay(1, size_of::<RegionId>())?;
    let signature = Bound::new(vec![region]).signature_charged(types, selected, 0, &pay)?;
    Ok(SyncFallback {
        member,
        callable,
        signature,
    })
}

fn specialization(
    facts: &mut Declarations,
    target: Argument,
) -> Result<Option<(DefId, TypeId, TypeId)>, &'static str> {
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return Ok(None);
    };
    let Some(member) = catalog.validated_role(LangItem::DropGlue)? else {
        return Ok(None);
    };
    let member = member.definition;
    if !super::super::drop_glue_member(facts, member)? {
        return Err("async cleanup lost its actual synchronous language operation");
    }
    let item = ItemId(member.0);
    let (callable, parameters) = facts
        .lifetimes
        .callables
        .registration(item)
        .ok_or("synchronous cleanup lost its actual callable template")?;
    let [formal] = parameters else {
        return Err("synchronous cleanup changed its type input arity");
    };
    let template = callable.signature;
    let bindings = [(*formal, target)];
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    let selected = Bound::parameters_captured_charged(types, &bindings, Vec::new(), &pay)?
        .apply_charged(types, template, &pay)?;
    let arguments = types.intern_arguments_observed::<true>(&[target], &pay)?;
    let callable = types.intern_observed::<true>(
        Kind::FunctionItem {
            item,
            signature: selected,
            arguments,
        },
        &pay,
    )?;
    Ok(Some((member, callable, selected)))
}
