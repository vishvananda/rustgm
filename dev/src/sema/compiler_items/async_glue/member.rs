//! Select the actual authored async destructor with its complete concrete receiver.
use crate::{
    resolve::{expansion::Report, package::Error},
    sema::{compiler_items::async_cleanup, dispatch::Dispatcher, model::Declarations},
    types::{ItemId, Kind, TypeId, arguments::Argument, instance::Instance, substitute::Bound},
};

/// The selected authored destructor still needs its ordinary deferred-body
/// and lifetime proofs. It is not the compiler-generated recursive glue.
pub(crate) fn selected(
    report: &Report,
    facts: &mut Declarations,
    target: TypeId,
) -> Result<Option<Instance>, Error> {
    let Some(Kind::Adt(item, _)) = facts.types.kind(target) else {
        return Ok(None);
    };
    let Some(owner) = facts
        .destructors
        .async_item(item)
        .map(|row| row.self_definition)
    else {
        return Ok(None);
    };
    let operation = async_cleanup::operation(report, facts)?
        .ok_or("selected async destructor lost its actual role")
        .map_err(Error::unlocated)?;
    let member = operation.member;
    let definition = facts
        .generics
        .implementations
        .as_deref()
        .and_then(|registry| registry.method(owner, member))
        .filter(|&actual| actual != member)
        .ok_or("async destructor requires its checked concrete implementation method")
        .map_err(Error::unlocated)?;
    let callable = trait_callable(facts, target, member).map_err(Error::unlocated)?;
    let first = facts
        .body_regions
        .probe_frontier()
        .map_err(Error::unlocated)?
        .max(1);
    let actual = Dispatcher::new(0, first)
        .map_err(Error::unlocated)?
        .select(facts, callable)
        .map_err(Error::unlocated)?;
    let Some(Kind::FunctionItem {
        item, signature, ..
    }) = facts.types.kind(actual)
    else {
        return Err(Error::unlocated(
            "async destructor lost its selected callable",
        ));
    };
    let Some(Kind::Function { result, .. }) = facts.types.kind(signature) else {
        return Err(Error::unlocated(
            "async destructor lost its selected signature",
        ));
    };
    if item.0 != definition.0
        || facts.authored_async_family(definition).map_err(Error::unlocated)?
            .is_none_or(|family| !matches!(facts.types.kind(result),
                Some(Kind::Opaque(identity, _)) if identity == family.identity && family.output == TypeId::UNIT))
    {
        return Err(Error::unlocated("selected async destructor changed its actual authored future"));
    }
    Instance::new(&facts.types, actual)
        .map(Some)
        .map_err(Error::unlocated)
}

fn trait_callable(
    facts: &mut Declarations,
    target: TypeId,
    member: crate::resolve::model::DefId,
) -> Result<TypeId, &'static str> {
    let item = ItemId(member.0);
    let (template, parameters) = facts
        .lifetimes
        .callables
        .registration(item)
        .ok_or("async destructor is missing its actual callable template")?;
    let [parameter] = parameters else {
        return Err("async destructor's actual callable must take only the Self argument");
    };
    if template.parameters != 0 {
        return Err("async destructor method has early-bound lifetime parameters");
    }
    let signature = template.signature;
    let actual = Argument::Type(target);
    let bindings = [(*parameter, actual)];
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    let signature = Bound::parameters_captured_charged(types, &bindings, Vec::new(), &pay)?
        .apply_charged(types, signature, &pay)?;
    let arguments = types.intern_arguments_observed::<true>(&[actual], &pay)?;
    types.intern_observed::<true>(
        Kind::FunctionItem {
            item,
            signature,
            arguments,
        },
        &pay,
    )
}
