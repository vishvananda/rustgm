//! Authenticate the generated coroutine's actual required method application.
use crate::{
    resolve::model::DefId,
    sema::{
        model::Declarations,
        nested_outputs::{GeneratorBlock, GeneratorProtocol},
    },
    types::{
        GenericArgs, Kind, TypeId,
        arguments::Argument,
        callable::Convention,
        parameters::predicates::{Bound, Predicate},
        traits::ApplicationId,
    },
};

pub(super) fn applies(
    facts: &Declarations,
    callable: TypeId,
    method: DefId,
    predicate: Predicate,
    block: &GeneratorBlock,
) -> Result<bool, &'static str> {
    let GeneratorProtocol::Coroutine {
        output,
        resume,
        returned,
        ..
    } = block.protocol
    else {
        return Ok(false);
    };
    if method != output.resume {
        return Ok(false);
    }
    let types = &facts.types;
    let Bound::Trait(trait_) = predicate.bound else {
        return Err("coroutine resume requires its ordinary source trait");
    };
    let nominal = types
        .trait_application(trait_)
        .ok_or("coroutine resume lost its actual Coroutine application")?;
    if nominal.item.0 != output.trait_.0 || !arguments(types, nominal.arguments, &[resume]) {
        return Err("coroutine resume changed its actual Resume argument");
    }
    let Some(Kind::FunctionItem { signature, .. }) = types.kind(callable) else {
        return Err("coroutine resume lost its actual required method");
    };
    let Some(Kind::Function {
        parameters,
        result,
        unsafe_: false,
        convention: Convention::RUST,
        bound_regions: 1,
    }) = types.kind(signature)
    else {
        return Err("coroutine resume changed its actual Rust signature");
    };
    let Some(&[receiver, argument]) = types.list(parameters) else {
        return Err("coroutine resume lost its actual Pin receiver or resume input");
    };
    if argument != resume
        || !matches!(types.kind(receiver), Some(Kind::Adt(pin, _)) if pin == output.pin)
    {
        return Err("coroutine resume changed its actual Pin receiver or resume input");
    }
    let pointer = crate::sema::compiler_items::drop_pin_pointer(facts, receiver)?;
    if !matches!(types.kind(pointer), Some(Kind::Reference { mutable: true, referent, region })
        if referent == block.result && region.bound_parts() == Some((0, 0)))
    {
        return Err("coroutine resume changed its checked pinned mutable Self");
    }
    let Some(Kind::Adt(state, state_arguments)) = types.kind(result) else {
        return Err("coroutine resume lost its actual CoroutineState");
    };
    let mut inputs = types
        .arguments(state_arguments)
        .ok_or("CoroutineState lost its actual yield and return payloads")?;
    let (Some(Argument::Type(yield_ty)), Some(Argument::Type(return_ty)), None) =
        (inputs.next(), inputs.next(), inputs.next())
    else {
        return Err("CoroutineState requires its actual yield and return payloads");
    };
    if state != output.state
        || !projection(
            types,
            (block.result, trait_),
            output.yield_member,
            block.item,
            yield_ty,
        )
        || !projection(
            types,
            (block.result, trait_),
            output.return_member,
            returned,
            return_ty,
        )
    {
        return Err("coroutine resume changed its actual CoroutineState payloads");
    }
    Ok(true)
}

fn arguments(types: &crate::types::Store, args: GenericArgs, expected: &[TypeId]) -> bool {
    types
        .arguments(args)
        .is_some_and(|args| args.eq(expected.iter().copied().map(Argument::Type)))
}

fn projection(
    types: &crate::types::Store,
    (subject, trait_): (TypeId, ApplicationId),
    member: DefId,
    expected: TypeId,
    actual: TypeId,
) -> bool {
    actual == expected
        || matches!(types.kind(actual), Some(Kind::Projection(projection))
            if projection.item.0 == member.0 && projection.subject == subject
                && projection.trait_application == trait_ && projection.arguments == GenericArgs::EMPTY)
}
