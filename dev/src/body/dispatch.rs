//! Resolve concrete trait operands before promotion, dependency discovery and body proof.
use super::{
    ir::{Body, Rvalue},
    regions::{Contract, Kind, Obligation},
};
use crate::support::hash::HashMap;
use crate::{
    resolve::model::DefId,
    sema::model::Declarations,
    types::{Kind as Type, RegionId, substitute::Bound},
};
mod callers;
mod copied_method_types;
mod non_type_enclosing;
mod originals;
pub(crate) use originals::{anonymous as original_anonymous, initializer as original_initializer};

/// Imported originals already number their own variables; reuse the ordinary
/// contract frontier without borrowing a local source namespace.
pub(in crate::body) fn imported_region_frontier(
    facts: &Declarations,
    contract: &Contract,
) -> Result<u32, &'static str> {
    callers::first_region(facts, contract, false)
}

/// Borrow the same actual member identity used by concrete operand dispatch.
pub(crate) fn trait_function(facts: &Declarations, value: &super::ir::Value) -> bool {
    matches!(value.kind, Rvalue::Function(id) if facts.associated.trait_owner(id).is_some())
}

pub(crate) fn resolve(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
) -> Result<(), String> {
    resolve_with_original(facts, body, contract, None, None)
}

pub(in crate::body) fn materialized(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
    scope: Option<&mut super::copy_requirements::materialized::InstanceScope>,
) -> Result<(), String> {
    resolve_with_original(facts, body, contract, None, scope)
}

pub(crate) fn resolve_prepared(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
    preparation: &mut dyn crate::sema::dispatch::Preparation,
) -> Result<(), crate::sema::dispatch::Failure> {
    resolve_using(facts, body, contract, None, None, Some(preparation))
}

fn resolve_with_original(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
    original: Option<originals::Parameters>,
    scope: Option<&mut super::copy_requirements::materialized::InstanceScope>,
) -> Result<(), String> {
    resolve_using(facts, body, contract, original, scope, None)
        .map_err(crate::sema::dispatch::Failure::message)
}

fn dispatch_nominal_coercions(
    facts: &mut Declarations,
    body: &Body,
    dispatcher: &mut crate::sema::dispatch::Dispatcher,
    preparation: &mut Option<&mut dyn crate::sema::dispatch::Preparation>,
) -> Result<(), crate::sema::dispatch::Failure> {
    if body.source.source().is_some() {
        for row in body.nominal_uses() {
            if let Some(service) = preparation.as_mut() {
                dispatcher.nominal_coercion(facts, row.from, row.to, Some(&mut **service))?;
            } else {
                dispatcher.nominal_coercion(facts, row.from, row.to, None)?;
            }
        }
        return Ok(());
    }
    for value in &body.values {
        if let Rvalue::Unsize {
            conversion: crate::types::unsizing::Conversion::Nominal { source, target },
            ..
        } = value.kind
        {
            if let Some(service) = preparation.as_mut() {
                dispatcher.nominal_coercion(facts, source, target, Some(&mut **service))?;
            } else {
                dispatcher.nominal_coercion(facts, source, target, None)?;
            }
        }
    }
    Ok(())
}

fn needs_dispatch(facts: &Declarations, body: &Body) -> Result<bool, &'static str> {
    Ok(!body.nominal_uses().is_empty()
        || body.values.iter().any(|value| {
            matches!(
                value.kind,
                Rvalue::AssociatedConstant(_)
                    | Rvalue::SourceAssociated(_)
                    | Rvalue::Unsize {
                        conversion: crate::types::unsizing::Conversion::Nominal { .. },
                        ..
                    }
            ) || trait_function(facts, value)
        })
        || super::invocation_entries::tupled::needed(facts, body)?)
}

fn resolve_using(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
    original: Option<originals::Parameters>,
    scope: Option<&mut super::copy_requirements::materialized::InstanceScope>,
    preparation: Option<&mut dyn crate::sema::dispatch::Preparation>,
) -> Result<(), crate::sema::dispatch::Failure> {
    facts.in_imported_body(body.source.source().is_none(), |facts| {
        resolve_using_inner(facts, body, contract, original, scope, preparation)
    })
}

fn resolve_using_inner(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
    mut original: Option<originals::Parameters>,
    mut scope: Option<&mut super::copy_requirements::materialized::InstanceScope>,
    mut preparation: Option<&mut dyn crate::sema::dispatch::Preparation>,
) -> Result<(), crate::sema::dispatch::Failure> {
    body.validate_nominal_inputs(facts)?;
    if !needs_dispatch(facts, body)? {
        return finish_using(facts, body, contract, scope.as_deref(), preparation);
    }
    let (mut caller, mut dispatcher) = callers::prepare(facts, body, contract)?;
    dispatch_nominal_coercions(facts, body, &mut dispatcher, &mut preparation)?;
    let mut replacements = HashMap::default();
    let check_nominal_uses = body.source.source().is_some();
    let nominal = body.resolved_callables.as_deref().map_or(
        &[][..],
        super::callable_inputs::CallableInputs::nominal_uses,
    );
    for (index, value) in body.values.iter_mut().enumerate() {
        if check_nominal_uses
            && matches!(
                value.kind,
                Rvalue::Unsize {
                    conversion: crate::types::unsizing::Conversion::Nominal { .. },
                    ..
                }
            )
            && nominal
                .binary_search_by_key(&index, |row| row.operation.0 as usize)
                .is_err()
        {
            return Err("nominal operation lacks its actual checked adjustment provenance".into());
        }
        if let Rvalue::AssociatedConstant(instance) = value.kind
            && let Some(parameters) = &mut original
            && parameters.deferred(facts, instance)?
        {
            continue;
        }
        if let Rvalue::AssociatedConstant(instance) = value.kind {
            value.kind = resolve_constant(
                facts,
                &mut dispatcher,
                caller.as_mut(),
                body.source.source().is_some(),
                instance,
                value.ty,
            )?;
            continue;
        }
        if let Rvalue::Function(id) = value.kind
            && facts.associated.trait_owner(id).is_some()
        {
            if let Some(parameters) = &mut original
                && parameters.deferred_function(facts, value.ty)?
            {
                continue;
            }
            let selected = if let Some(service) = &mut preparation {
                dispatcher.select_prepared(facts, value.ty, &mut **service)?
            } else {
                dispatcher.select(facts, value.ty)?
            };
            if selected != value.ty {
                replacements.insert(value.ty, selected);
            }
        }
    }
    if let Some(parameters) = original {
        parameters.validate(facts)?;
    }
    if !replacements.is_empty() {
        copied_method_types::select(
            facts,
            (body, contract),
            &mut dispatcher,
            &mut replacements,
            &mut preparation,
        )?;
        let originals = replacements.keys().copied().collect::<Vec<_>>();
        let mut fold = Bound::selected_items(&facts.types, replacements)?;
        if let Some(scope) = scope.as_deref_mut() {
            scope.rewrite(facts, body, contract, &mut fold)?;
        }
        copied_method_types::retain_source_targets(facts, body, &mut fold)?;
        rewrite(facts, body, contract, &mut fold)?;
        retain_initializer_targets(facts, body, &originals, &mut fold)?;
    }
    let members = select_members(facts, &mut dispatcher, body, &mut preparation)?;
    retain_proof(body, contract, dispatcher.finish());
    finish_using(facts, body, contract, scope.as_deref(), preparation)?;
    super::invocation_entries::install_members(facts, body, members).map_err(Into::into)
}

/// Call operators read their receivers after the selected items are folded;
/// each selected member's proof joins this body's dispatch proof. A reference
/// whose call forwards to its nominal referent executes the referent's member.
fn resolve_constant(
    facts: &mut Declarations,
    dispatcher: &mut crate::sema::dispatch::Dispatcher,
    caller: Option<&mut crate::sema::values::execution::BodyCaller<'_>>,
    is_source: bool,
    instance: crate::sema::values::Instance,
    ty: crate::types::TypeId,
) -> Result<Rvalue, String> {
    if is_source && crate::sema::values::execution::BodyCaller::needed(facts, instance, ty)? {
        let witness = caller
            .ok_or("missing body source caller")?
            .prepare(facts, dispatcher, instance, ty)?;
        return Ok(match witness {
            crate::sema::values::execution::PreparedConstant::Selected(selected) => {
                facts.constant_targets.insert(instance, selected);
                Rvalue::AssociatedConstant(selected)
            }
            crate::sema::values::execution::PreparedConstant::Source(source) => {
                Rvalue::SourceAssociated(source)
            }
        });
    }
    let mut selected = dispatcher.constant(facts, instance)?;
    if !is_source && !facts.types.arguments_are_concrete(selected.arguments)? {
        let mut erase = Bound::vtable();
        let candidate = selected.substitute(&mut facts.types, &mut erase)?;
        if facts.types.arguments_are_concrete(candidate.arguments)? {
            selected = candidate;
        }
    }
    facts.constant_targets.insert(instance, selected);
    Ok(Rvalue::AssociatedConstant(selected))
}

fn select_members(
    facts: &mut Declarations,
    dispatcher: &mut crate::sema::dispatch::Dispatcher,
    body: &Body,
    preparation: &mut Option<&mut dyn crate::sema::dispatch::Preparation>,
) -> Result<
    Vec<(
        super::ir::ValueId,
        super::invocation_entries::tupled::Member,
    )>,
    crate::sema::dispatch::Failure,
> {
    let mut members = Vec::new();
    for mut request in super::invocation_entries::tupled::requests(facts, body)? {
        let forwarded = request.forwards()
            && match preparation {
                Some(service) => {
                    dispatcher.forwards_call(facts, request.item(), Some(&mut **service))?
                }
                None => dispatcher.forwards_call(facts, request.item(), None)?,
            };
        let item = if forwarded {
            request.forward()?
        } else {
            request.item()
        };
        let selected = if let Some(service) = preparation {
            dispatcher.select_prepared(facts, item, &mut **service)?
        } else {
            dispatcher.select(facts, item)?
        };
        members.push(request.finish(facts, selected)?);
    }
    Ok(members)
}

pub(in crate::body) fn retain_proof(
    body: &Body,
    contract: &mut Contract,
    proof: crate::sema::dispatch::Obligations,
) {
    if proof.has_quantified() {
        contract
            .proofs
            .push(crate::body::regions::Proof::new(body.source, proof));
        return;
    }
    let mut obligations = proof
        .regions
        .map(|id| Obligation {
            source: body.source.into(),
            kind: Kind::Variable {
                id: RegionId(id),
                needs_provenance: false,
            },
        })
        .collect::<Vec<_>>();
    obligations.append(&mut contract.obligations);
    obligations.extend(proof.equalities.into_iter().map(|pair| Obligation {
        source: body.source.into(),
        kind: Kind::Equality(pair),
    }));
    obligations.extend(proof.outlives.into_iter().map(|pair| Obligation {
        source: body.source.into(),
        kind: Kind::Outlives(pair),
    }));
    obligations.extend(proof.types.into_iter().map(|(ty, shorter)| Obligation {
        source: body.source.into(),
        kind: Kind::TypeOutlives { ty, shorter },
    }));
    contract.obligations = obligations;
}

fn finish_using(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
    scope: Option<&super::copy_requirements::materialized::InstanceScope>,
    preparation: Option<&mut dyn crate::sema::dispatch::Preparation>,
) -> Result<(), crate::sema::dispatch::Failure> {
    super::invocation_entries::select(facts, body, contract)?;
    match preparation {
        Some(service) => {
            super::copy_requirements::prepare_selected(facts, body, contract, scope, service)
        }
        None => super::copy_requirements::prepare_scoped(facts, body, contract, scope)
            .map_err(Into::into),
    }
}
pub(super) fn copy_frontier(
    facts: &Declarations,
    contract: &Contract,
) -> Result<u32, &'static str> {
    callers::first_region(facts, contract, false)
}

fn rewrite(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
    fold: &mut Bound,
) -> Result<(), &'static str> {
    if !body.caller_sites().is_empty() {
        facts.charge_caller_inputs(body.caller_sites().len(), 0)?;
        body.validate_caller_sites()?;
    }
    if let super::ir::Owner::Function {
        execution: Some(signature),
        ..
    }
    | super::ir::Owner::Closure {
        execution: Some(signature),
        ..
    } = &mut body.owner
    {
        *signature = fold.apply(&mut facts.types, *signature)?;
    }
    if let super::ir::Owner::AsyncApplication { signature, .. } = &mut body.owner {
        *signature = fold.apply(&mut facts.types, *signature)?;
    }
    body.result = fold.apply(&mut facts.types, body.result)?;
    for local in &mut body.locals {
        local.ty = fold.apply(&mut facts.types, local.ty)?;
    }
    for projection in &mut body.projections {
        projection.ty = fold.apply(&mut facts.types, projection.ty)?;
    }
    for value in &mut body.values {
        value.ty = fold.apply(&mut facts.types, value.ty)?;
        match &mut value.kind {
            Rvalue::Function(id) => {
                let Some(Type::FunctionItem { item, .. }) = facts.types.kind(value.ty) else {
                    return Err("dispatched operand is not a function item");
                };
                *id = DefId(item.0);
            }
            Rvalue::Call { signature, .. }
            | Rvalue::Invoke { signature, .. }
            | Rvalue::Await { signature, .. } => {
                *signature = fold.apply(&mut facts.types, *signature)?;
            }
            Rvalue::Intrinsic { instance, .. } => {
                let ty = fold.apply(&mut facts.types, instance.ty())?;
                *instance = crate::types::instance::Instance::new(&facts.types, ty)?;
            }
            Rvalue::Unsize { conversion, .. } => {
                *conversion = conversion
                    .try_map(|ty| fold.apply(&mut facts.types, ty))?
                    .resolved(&facts.types)?;
            }
            _ => {}
        }
        facts.aggregates.prepare(&mut facts.types, value.ty)?;
    }
    body.rewrite_caller_inputs(facts, fold)?;
    for obligation in &mut contract.obligations {
        match &mut obligation.kind {
            Kind::Coercion {
                actual, expected, ..
            } => {
                *actual = fold.apply(&mut facts.types, *actual)?;
                *expected = fold.apply(&mut facts.types, *expected)?;
            }
            Kind::ScopedWellFormed { ty, .. } => {
                *ty = fold.apply_inside(&mut facts.types, *ty, 1)?;
            }
            Kind::WellFormed(ty) | Kind::TypeOutlives { ty, .. } => {
                *ty = fold.apply(&mut facts.types, *ty)?;
            }
            _ => {}
        }
    }
    for evidence in &mut contract.proofs {
        evidence.proof.substitute(&mut facts.types, fold)?;
    }
    if let Some(pending) = &mut contract.builtins {
        for (_, predicate) in &mut std::sync::Arc::make_mut(pending).predicates {
            *predicate = fold.predicate(&mut facts.types, *predicate)?;
            facts.aggregates.prepare(&mut facts.types, predicate.ty)?;
        }
    }
    for clause in &mut contract.type_assumptions {
        *clause = fold.clause(&mut facts.types, *clause)?;
    }
    if let Some(signature) = &mut contract.signature {
        *signature = fold.apply(&mut facts.types, *signature)?;
    }
    Ok(())
}

// Initializer operands retain these exact selected identities for later constant demand.
fn retain_initializer_targets(
    facts: &mut Declarations,
    body: &Body,
    originals: &[crate::types::TypeId],
    fold: &mut Bound,
) -> Result<(), &'static str> {
    if matches!(
        body.owner,
        super::ir::Owner::Initializer { .. } | super::ir::Owner::AnonymousConstant
    ) {
        for &original in originals {
            let selected = fold.apply(&mut facts.types, original)?;
            facts
                .generics
                .constant_callable_targets
                .insert(original, selected);
        }
    }
    Ok(())
}
