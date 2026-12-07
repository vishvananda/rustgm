//! An await consumes the defining provider's actual by-value conversion and poll methods.
use super::protocol;
use crate::types::arguments::Argument;
use crate::{
    resolve::{expansion::Report, model::DefId, package::Error},
    sema::{iteration::Call, members::VariantId, model::Declarations, protocol_plans},
    support::bindings::LangItem,
    syntax::ast::{Kind as Syntax, Unary},
    types::{ItemId, Kind, TypeId, callable::Convention},
};

pub(in crate::sema) struct Protocol {
    pub into_future: DefId,
    pub poll_method: DefId,
    pub pin: ItemId,
    pub poll: ItemId,
    pub ready: VariantId,
    pub pending: VariantId,
}

pub(in crate::sema) fn select(facts: &mut Declarations) -> Result<Protocol, &'static str> {
    let into_future = into_future(facts)?;
    let poll = protocol::require(facts)?;
    Ok(Protocol {
        into_future,
        poll_method: poll.method,
        pin: poll.pin,
        poll: poll.poll,
        ready: poll.ready,
        pending: poll.pending,
    })
}

fn into_future(facts: &Declarations) -> Result<DefId, &'static str> {
    let catalog = facts
        .source_bindings
        .as_deref()
        .ok_or("await requires its actual source roles")?;
    let method = catalog
        .validated_language(LangItem::IntoFutureIntoFuture)?
        .ok_or("await requires its actual IntoFuture::into_future role")?;
    let owner = method
        .parent
        .ok_or("IntoFuture method lost its actual trait")?;
    let self_type = facts
        .associated
        .schema(owner)
        .ok_or("IntoFuture lost its actual Self schema")?
        .self_type;
    let header = facts
        .function_header(method.definition)?
        .ok_or("IntoFuture method lost its actual signature")?;
    if facts.associated.trait_owner(method.definition) != Some(owner)
        || header.declaration.source() != Some(method.origin)
        || header.body.is_some()
        || facts.is_const_function(method.definition)
        || !matches!(facts.types.kind(header.signature), Some(Kind::Function {
            parameters, unsafe_: false, convention: Convention::RUST, bound_regions: 0, ..
        }) if facts.types.list(parameters) == Some([self_type].as_slice()))
    {
        return Err("await requires the actual required safe by-value IntoFuture method");
    }
    Ok(method.definition)
}

pub(in crate::sema) fn check_plan(
    report: &Report,
    facts: &Declarations,
    plan: protocol_plans::Plan,
) -> Result<bool, Error> {
    let protocol_plans::Kind::Await {
        operand,
        into_future,
        poll,
        future,
        output,
        variants,
    } = plan.kind
    else {
        return Ok(false);
    };
    let error = |message| Declarations::error(report, plan.node, message);
    let actual = report
        .package
        .unit(plan.node.file)
        .configured
        .ast
        .node(plan.node.node)
        .kind;
    if !matches!(actual, Syntax::Unary { op: Unary::Await, operand: written } if operand == written)
    {
        return Err(error("await plan changed its actual source operation"));
    }
    check_calls(facts, into_future, poll, future, output, variants).map_err(error)?;
    Ok(true)
}

fn check_calls(
    facts: &Declarations,
    into: Call,
    poll: Call,
    future: TypeId,
    output: TypeId,
    variants: [VariantId; 2],
) -> Result<(), &'static str> {
    let catalog = facts
        .source_bindings
        .as_deref()
        .ok_or("await lost its actual source roles")?;
    let role = |item| {
        catalog
            .validated_language(item)?
            .ok_or("await lost a completed source role")
    };
    let poll_method = role(LangItem::FuturePoll)?;
    let pin = ItemId(role(LangItem::Pin)?.definition.0);
    let poll_type = ItemId(role(LangItem::Poll)?.definition.0);
    let [ready, pending] = variants;
    if facts.members.at_node(role(LangItem::PollReady)?.origin) != Some(ready)
        || facts.members.at_node(role(LangItem::PollPending)?.origin) != Some(pending)
    {
        return Err("await changed its actual Ready and Pending variants");
    }
    let (inputs, result) = call(facts, into, into_future(facts)?)?;
    let (parameters, polled) = call(facts, poll, poll_method.definition)?;
    let [receiver, context] = parameters else {
        return Err("await poll changed its actual receiver and context");
    };
    let context_type = ItemId(role(LangItem::Context)?.definition.0);
    let context = matches!(facts.types.kind(*context), Some(Kind::Reference { mutable: true, referent, .. })
        if matches!(facts.types.kind(referent), Some(Kind::Adt(item, arguments)) if item == context_type
            && facts.types.arguments(arguments).is_some_and(|mut args|
                matches!(args.next(), Some(crate::types::arguments::Argument::Lifetime(_))) && args.next().is_none())));
    if inputs.len() != 1
        || !context
        || result != future
        || field(facts, *receiver, pin).is_none_or(|pointer| {
            !matches!(facts.types.kind(pointer), Some(Kind::Reference { mutable: true, referent, .. }) if referent==future)
        })
        || field(facts, polled, poll_type) != Some(output)
    {
        return Err("await changed its converted future or polled output type");
    }
    Ok(())
}

fn call(
    facts: &Declarations,
    selected: Call,
    method: DefId,
) -> Result<(&[TypeId], TypeId), &'static str> {
    if !matches!(facts.types.kind(selected.callable), Some(Kind::FunctionItem { item, .. }) if item.0 == method.0)
    {
        return Err("await changed its actual selected source callable");
    }
    let Some(Kind::Function {
        parameters,
        result,
        bound_regions: 0,
        unsafe_: false,
        convention: Convention::RUST,
        ..
    }) = facts.types.kind(selected.signature)
    else {
        return Err("await changed its actual Rust call signature");
    };
    Ok((
        facts
            .types
            .list(parameters)
            .ok_or("await call lost its inputs")?,
        result,
    ))
}

fn field(facts: &Declarations, ty: TypeId, expected: ItemId) -> Option<TypeId> {
    let Kind::Adt(item, arguments) = facts.types.kind(ty)? else {
        return None;
    };
    let mut arguments = facts.types.arguments(arguments)?;
    match (arguments.next(), arguments.next()) {
        (Some(crate::types::arguments::Argument::Type(field)), None) if item == expected => {
            Some(field)
        }
        _ => None,
    }
}

fn imported_role(facts: &Declarations, item: LangItem) -> Result<DefId, &'static str> {
    facts
        .source_bindings
        .as_deref()
        .ok_or("source await requires the actual compiler bindings")?
        .validated_role(item)?
        .map(|role| role.definition)
        .ok_or("source await requires its actual completed protocol role")
}

pub(crate) fn checked_ready(facts: &Declarations) -> Result<VariantId, &'static str> {
    facts
        .members
        .constructor(imported_role(facts, LangItem::PollReady)?)
        .ok_or("source await lost the actual Poll::Ready constructor")
}

/// The imported value carries no dispatch or conversion proof. Its poll
/// operand must be the actual trait method applied to the converted child.
pub(crate) fn check_suspension(
    facts: &Declarations,
    poll: TypeId,
    signature: TypeId,
    future: TypeId,
    output: TypeId,
) -> Result<(), &'static str> {
    let method = imported_role(facts, LangItem::FuturePoll)?;
    let ready = |role| imported_role(facts, role).map(|definition| ItemId(definition.0));
    let pin = ready(LangItem::Pin)?;
    let poll_type = ready(LangItem::Poll)?;
    let context_type = ready(LangItem::Context)?;
    let Some(Kind::FunctionItem {
        item, arguments, ..
    }) = facts.types.kind(poll)
    else {
        return Err("source await requires an applied Future::poll item");
    };
    let mut args = facts
        .types
        .arguments(arguments)
        .ok_or("source await lost the child Self argument")?;
    if item.0 != method.0 || args.next() != Some(Argument::Type(future)) || args.next().is_some() {
        return Err("source await changed its actual child poll application");
    }
    let (parameters, result) = call(
        facts,
        Call {
            callable: poll,
            signature,
        },
        method,
    )?;
    let [receiver, context] = parameters else {
        return Err("source await poll lost its receiver and context");
    };
    let context = matches!(facts.types.kind(*context), Some(Kind::Reference { mutable: true, referent, .. })
        if matches!(facts.types.kind(referent), Some(Kind::Adt(item, arguments)) if item == context_type
            && facts.types.arguments(arguments).is_some_and(|mut args|
                matches!(args.next(), Some(Argument::Lifetime(_))) && args.next().is_none())));
    if !context || field(facts, result, poll_type) != Some(output)
        || field(facts, *receiver, pin).is_none_or(|pointer| {
            !matches!(facts.types.kind(pointer), Some(Kind::Reference { mutable: true, referent, .. }) if referent == future)
        })
    {
        return Err("source await changed its child poll receiver, context or result");
    }
    Ok(())
}
