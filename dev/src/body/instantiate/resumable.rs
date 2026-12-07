//! Specialize the checked generator before copying it into the resume entry.
use super::{Bound, Cleanup, Context, Declarations, Inputs, Materialized, Premises, contracts};
use crate::{
    body::{ir::Body, regions::Contract, templates::Template},
    types::{Kind, TypeId},
};

pub(crate) fn generator_application(
    facts: &mut Declarations,
    template: &Template,
    input: &Contract,
    generator: TypeId,
) -> Result<Option<Body>, String> {
    let original = crate::body::generators::original(facts, &template.body)?;
    if input.key != template.body.key() || input.source != original.origin {
        return Err("generator application changed its original proof context".into());
    }
    if original.result == generator {
        return Ok(None);
    }
    let (Some(Kind::Opaque(expected, formal)), Some(Kind::Opaque(actual, arguments))) = (
        facts.types.kind(original.result),
        facts.types.kind(generator),
    ) else {
        return Err("generator application requires its checked result type".into());
    };
    if actual != expected || facts.types.contains_parameters(generator) != Some(false) {
        return Err("generator application requires its concrete checked body family".into());
    }
    let selected = facts.resumable_application(generator)?;
    let captures =
        Bound::captured_inputs_charged(&facts.types, formal, arguments, &|work, bytes| {
            facts.charge_caller_inputs(work, bytes)
        })?;
    let mut inputs = Inputs {
        caller: crate::sema::values::execution::CallerInstance::Original,
        instance: None,
        bindings: captures.bindings,
        captures: captures.regions,
        comparison: None,
        connections: None,
    };
    let (mut fold, mut contract) =
        contracts::specialize(facts, (input, &[]), &mut inputs, Premises::Required)?;
    facts.charge_caller_inputs(
        template
            .body
            .values
            .len()
            .saturating_add(template.body.locals.len()),
        template.retained_bytes(),
    )?;
    let mut cleanup = Cleanup::sparse(facts);
    let (body, destruction) = super::materialize(
        facts,
        template,
        super::anonymous::Selection::Resumable(selected),
        &mut fold,
        Some(&mut contract),
        None,
        Context {
            premises: Premises::Required,
            caller: None,
            cleanup: Some(&mut cleanup),
        },
    )?;
    if contract.signature != Some(selected.signature)
        || !crate::borrow::loans::templates::no_cleanup(&destruction)
    {
        return Err(
            "generator application requires its checked signature and cleanup-free storage".into(),
        );
    }
    let mut materialized = Materialized {
        body,
        destruction,
        contract,
        copy_scope: None,
    };
    materialized.resolve(facts)?;
    Ok(Some(materialized.body))
}
