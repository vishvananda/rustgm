//! Specialize typed obligations while separating caller and callee lifetime scopes.
#[cfg(test)]
#[path = "../../../tests/invariants/uncaptured_debts.rs"]
mod tests;
use super::{Bound, Declarations, Inputs};
use crate::{
    body::regions::{Contract, Kind, NestedRequirements},
    types::{Kind as Type, RegionId, arguments::Argument, instance::Instance, outlives::Queries},
};

#[derive(Clone, Copy)]
enum ResultRequest {
    None,
    Source(crate::types::TypeId),
    Conditional(crate::types::TypeId),
}
pub(super) fn specialize(
    facts: &mut Declarations,
    source: (&Contract, &[NestedRequirements]),
    inputs: &mut Inputs,
    premises: super::Premises,
) -> Result<(Bound, Contract), &'static str> {
    let (bound, contract, _, _) = prepare::<false>(
        facts,
        source,
        inputs,
        premises,
        ResultRequest::None,
        false,
        None,
    )?;
    Ok((bound, contract))
}
/// Retain the actual input mapping for the single consumed generated-poll preparation.
pub(super) fn async_body(
    facts: &mut Declarations,
    original: &Contract,
    inputs: &mut Inputs,
) -> Result<(Bound, Contract, Bound), &'static str> {
    let (bound, contract, _, regions) = prepare::<true>(
        facts,
        (original, &[]),
        inputs,
        super::Premises::Required,
        ResultRequest::None,
        false,
        None,
    )?;
    Ok((bound, contract, regions))
}
pub(super) fn initializer(
    facts: &mut Declarations,
    original: &Contract,
    inputs: &mut Inputs,
) -> Result<(Bound, Contract), &'static str> {
    let close_static = !inputs.captures.is_empty()
        && inputs
            .captures
            .iter()
            .all(|&region| region == RegionId::STATIC);
    let (bound, contract, _, _) = prepare::<false>(
        facts,
        (original, &[]),
        inputs,
        super::Premises::Required,
        ResultRequest::None,
        close_static,
        None,
    )?;
    Ok((bound, contract))
}
pub(super) fn source_result(
    facts: &mut Declarations,
    original: &Contract,
    inputs: &mut Inputs,
    requested: crate::types::TypeId,
) -> Result<(Bound, Contract, crate::types::TypeId), &'static str> {
    let (bound, contract, imported, _) = prepare::<false>(
        facts,
        (original, &[]),
        inputs,
        super::Premises::Required,
        ResultRequest::Source(requested),
        false,
        None,
    )?;
    Ok((
        bound,
        contract,
        imported.ok_or("source result import was lost")?,
    ))
}
pub(super) fn conditional_result(
    facts: &mut Declarations,
    original: &Contract,
    inputs: &mut Inputs,
    requested: crate::types::TypeId,
) -> Result<(Bound, Contract, crate::types::TypeId), &'static str> {
    let (bound, contract, imported, _) = prepare::<false>(
        facts,
        (original, &[]),
        inputs,
        super::Premises::Required,
        ResultRequest::Conditional(requested),
        false,
        None,
    )?;
    Ok((
        bound,
        contract,
        imported.ok_or("conditional result import was lost")?,
    ))
}
pub(super) fn rigid_initializer(
    facts: &mut Declarations,
    original: &Contract,
    inputs: &mut Inputs,
    parameters: Vec<crate::types::parameters::ParameterId>,
) -> Result<(Bound, Contract), &'static str> {
    let (bound, contract, _, _) = prepare::<false>(
        facts,
        (original, &[]),
        inputs,
        super::Premises::Required,
        ResultRequest::None,
        false,
        Some(parameters),
    )?;
    Ok((bound, contract))
}
/// A lending future has a closure's conditional output interface even
/// though its execution original is authenticated as an `AsyncBody`.
fn authored_lending(facts: &Declarations, original: &Contract) -> bool {
    let crate::body::ir::BodyKey::AsyncBody(identity) = original.key else {
        return false;
    };
    facts
        .opaques
        .declarations
        .get(&identity)
        .and_then(|declaration| facts.function_indices.get(&declaration.owner))
        .and_then(|&index| facts.functions.get(index))
        .and_then(|function| facts.lending_constructor(function))
        .is_some_and(|closure| {
            original.source.source() == Some(closure.semantic_source())
                && closure.execution.map(|execution| execution.signature) == original.signature
        })
}

fn prepare<const CAPTURES: bool>(
    facts: &mut Declarations,
    (original, nested): (&Contract, &[NestedRequirements]),
    inputs: &mut Inputs,
    premises: super::Premises,
    request: ResultRequest,
    close_static: bool,
    parameters: Option<Vec<crate::types::parameters::ParameterId>>,
) -> Result<(Bound, Contract, Option<crate::types::TypeId>, Bound), &'static str> {
    let retain_output = matches!(request, ResultRequest::Conditional(_));
    let mut requested = match request {
        ResultRequest::None => None,
        ResultRequest::Source(ty) | ResultRequest::Conditional(ty) => Some(ty),
    };
    let mut contract = original.clone();
    for requirements in nested {
        contract.obligations.extend_from_slice(requirements);
    }
    let closure = matches!(original.key, crate::body::ir::BodyKey::Closure(_));
    let lending_output = CAPTURES && original.output.is_some() && authored_lending(facts, original);
    let checked_creator =
        matches!(premises, super::Premises::Declared) && inputs.connections.is_some();
    if !retain_output
        && (closure
            || lending_output
            || requested.is_some()
                && matches!(original.key, crate::body::ir::BodyKey::Anonymous(_)))
    {
        // Reprove the complete child without assuming its conditional conclusion.
        // A closure's formation obligations are its own source facts, so they
        // move into a caller's namespace with the rest of its contract.
        super::closures::formation(facts, &mut contract, checked_creator);
    }
    if retain_output {
        super::caller_transport::conditional_contract(facts, &mut contract, inputs.caller)?;
    } else {
        super::caller_transport::contract(facts, &mut contract, inputs.caller)?;
    }
    let regions = import_regions::<CAPTURES>(facts, inputs, original.universals, &mut requested)?;
    let mut bound = if close_static {
        Bound::parameters_captured(&facts.types, &inputs.bindings, inputs.captures.clone())?
    } else {
        Bound::parameters(&facts.types, &inputs.bindings)?
    };
    if closure && retain_output {
        super::closures::formation(facts, &mut contract, checked_creator);
    }
    if inputs.connections.is_some() && matches!(premises, super::Premises::Declared) {
        contract
            .assumptions
            .extend_from_slice(super::closures::conditions(facts, original.key)?);
    }
    if let Some(pending) = &mut contract.builtins {
        let pending = std::sync::Arc::make_mut(pending);
        pending.environment = None;
        pending.clear_source_copy();
        if let Some(requirements) = &mut pending.source_copy {
            for goal in &mut std::sync::Arc::make_mut(requirements).goals {
                *goal = bound.predicate(&mut facts.types, *goal)?;
            }
        }
        for (_, predicate) in &mut pending.predicates {
            *predicate = bound.predicate(&mut facts.types, *predicate)?;
            facts.aggregates.prepare(&mut facts.types, predicate.ty)?;
        }
    }
    connect_inputs(facts, inputs, &regions, &mut contract)?;
    contract.universals = original
        .universals
        .checked_add(
            u32::try_from(regions.universal_count()).map_err(|_| "too many instance lifetimes")?,
        )
        .ok_or("too many instance lifetimes")?;
    contract.parameters = parameters.unwrap_or_default();
    if let Some(signature) = &mut contract.signature {
        // Body signatures express their parameter roots inside the body binder.
        // Ordinary callable types visited below retain their nested binder.
        *signature = bound.signature(&mut facts.types, *signature, contract.universals)?;
    }
    substitute_contract_types(&mut facts.types, &mut contract, &mut bound)?;
    if let Some(connections) = &mut inputs.connections
        && let Some(proof) = connections.proof.take()
    {
        super::closures::retain_proof(
            facts,
            &mut contract,
            proof,
            connections.slots.iter().copied(),
        )?;
    }
    argument_assumptions(facts, inputs, premises, &mut contract)?;
    Ok((bound, contract, requested, regions))
}

/// Apply the selected types to the contract's predicates and retained proofs.
fn substitute_contract_types(
    types: &mut crate::types::Store,
    contract: &mut Contract,
    bound: &mut Bound,
) -> Result<(), &'static str> {
    for clause in &mut contract.type_assumptions {
        *clause = bound.clause(types, *clause)?;
    }
    for obligation in &mut contract.obligations {
        match &mut obligation.kind {
            Kind::Membership { captures, .. } => {
                *captures = bound.apply_arguments(types, *captures)?;
            }
            Kind::Coercion {
                actual, expected, ..
            } => {
                *actual = bound.apply(types, *actual)?;
                *expected = bound.apply(types, *expected)?;
            }
            Kind::ScopedWellFormed { ty, .. } => {
                *ty = bound.apply_inside(types, *ty, 1)?;
            }
            Kind::WellFormed(ty) | Kind::TypeOutlives { ty, .. } => {
                *ty = bound.apply(types, *ty)?;
            }
            _ => {}
        }
    }
    for evidence in &mut contract.proofs {
        evidence.proof.substitute(types, bound)?;
    }
    Ok(())
}

/// Selected argument formation is caller evidence, including erased arguments.
fn argument_assumptions(
    facts: &mut Declarations,
    inputs: &Inputs,
    premises: super::Premises,
    contract: &mut Contract,
) -> Result<(), &'static str> {
    // Instantiation sites have checked argument well-formedness. Retain those
    // structural relations as assumptions in this separate proof universe,
    // including arguments absent from the signature's runtime parameters.
    let arguments = inputs.bindings.iter().filter_map(|&(_, argument)| {
        if let Argument::Type(ty) = argument {
            Some(ty)
        } else {
            None
        }
    });
    let mut storage = Vec::new();
    if matches!(premises, super::Premises::Declared) {
        // Native dispatch on an opaque value uses the selected representation
        // at these same captures. Its reference fields are already formed by
        // the defining body, even though the public type hides their bounds.
        for ty in arguments.clone() {
            if matches!(facts.types.kind(ty), Some(Type::Opaque(..))) {
                storage.push(ty);
            }
        }
        if !storage.is_empty() {
            facts.prepare_opaque_storage()?;
            for ty in &mut storage {
                *ty = facts.types.storage_head(*ty).unwrap_or(*ty);
            }
        }
    }
    let roots = arguments.chain(storage.iter().copied());
    for ty in roots.clone() {
        facts
            .lifetimes
            .nominal_requirements
            .prepare(&mut facts.types, ty)?;
    }
    let mut queries = Queries::new(
        &facts.types,
        &facts.lifetimes.nominal_requirements,
        &facts.lifetimes.callables,
    );
    let mut projections = Vec::new();
    for ty in roots {
        let requirements = queries.symbolic_requirements(ty)?;
        if !requirements.scalars.parameters.is_empty() {
            return Err("instance contract retains generic argument requirements");
        }
        contract
            .assumptions
            .extend_from_slice(requirements.scalars.regions);
        projections.extend_from_slice(requirements.projections);
    }
    let mut folds = crate::support::hash::HashMap::default();
    for (projection, shorter) in projections {
        let ty = if projection.depth == 0 {
            projection.ty
        } else {
            folds
                .entry(projection.depth)
                .or_insert_with(|| Bound::lower(projection.depth))
                .apply(&mut facts.types, projection.ty)?
        };
        contract.type_assumptions.push(
            crate::types::parameters::predicates::Predicate {
                ty,
                bound: crate::types::parameters::predicates::Bound::Outlives(shorter),
            }
            .into(),
        );
    }
    Ok(())
}

/// Import all source identities through one folder before specializing body facts.
fn import_regions<const CHARGED: bool>(
    facts: &mut Declarations,
    inputs: &mut Inputs,
    universals: u32,
    requested: &mut Option<crate::types::TypeId>,
) -> Result<Bound, &'static str> {
    let mut regions = if CHARGED {
        Bound::universals_charged(universals, &|work, bytes| {
            facts.charge_caller_inputs(work, bytes)
        })?
    } else {
        Bound::universals(universals)
    };
    for capture in &mut inputs.captures {
        *capture = regions.region_observed::<CHARGED>(*capture, 0, &|work, bytes| {
            facts.charge_caller_inputs(work, bytes)
        })?;
    }
    if let Some(connections) = &mut inputs.connections {
        for (_, actual) in &mut connections.slots {
            *actual = regions.region_observed::<CHARGED>(*actual, 0, &|work, bytes| {
                facts.charge_caller_inputs(work, bytes)
            })?;
        }
        for (a, b) in &mut connections.equalities {
            *a = regions.region_observed::<CHARGED>(*a, 0, &|work, bytes| {
                facts.charge_caller_inputs(work, bytes)
            })?;
            *b = regions.region_observed::<CHARGED>(*b, 0, &|work, bytes| {
                facts.charge_caller_inputs(work, bytes)
            })?;
        }
    }
    for (_, argument) in &mut inputs.bindings {
        *argument = if CHARGED {
            let (types, payments) = facts.caller_input_store()?;
            regions.apply_argument_charged(types, *argument, &|work, bytes| {
                payments.charge(work, bytes)
            })?
        } else {
            regions.apply_argument(&mut facts.types, *argument)?
        };
    }
    if CHARGED
        && (inputs.comparison.is_some() || inputs.connections.is_some() || requested.is_some())
    {
        return Err("async capture import has an unexpected callable result or receiver context");
    }
    if let Some((expected, actual)) = &mut inputs.comparison {
        *expected = regions.apply(&mut facts.types, *expected)?;
        *actual = regions.apply(&mut facts.types, *actual)?;
    }
    if let Some(result) = requested {
        let before = regions.steps;
        *result = regions.apply(&mut facts.types, *result)?;
        facts.body_work.canonical_steps += regions.steps - before;
    }
    Ok(regions)
}

/// Reconnect imported argument lifetimes with the template's original early slots.
/// The call already supplies these exact identities; its late binders remain local.
fn early_identities(
    facts: &Declarations,
    instance: Instance,
    regions: &Bound,
    contract: &mut Contract,
) -> Result<(), &'static str> {
    if regions.universal_count() == 0 {
        return Ok(());
    }
    if matches!(facts.types.kind(instance.ty()), Some(Type::Closure { .. })) {
        // Closure captures carry the immediate enclosing body's complete prefix,
        // including late lifetimes; they are connected separately above.
        return Ok(());
    }
    let Some(Type::FunctionItem {
        item, arguments, ..
    }) = facts.types.kind(instance.ty())
    else {
        return Err("instance lifetime mapping requires a function item");
    };
    let callable = facts
        .lifetimes
        .callables
        .get(item)
        .ok_or("missing instance callable")?;
    if let Some(implementation) = facts
        .destructors
        .method(crate::resolve::model::DefId(item.0))
    {
        return destructor_identities(
            facts,
            implementation,
            arguments,
            callable.parameters,
            regions,
            contract,
        );
    }
    let scheme = facts
        .lifetimes
        .functions
        .get(&crate::resolve::model::DefId(item.0));
    if let Some(scheme) = scheme
        && scheme.captures as usize + scheme.early.len() != callable.parameters as usize
    {
        return Err("instance early lifetime slots disagree with its template");
    }
    for (index, argument) in facts
        .types
        .arguments(arguments)
        .ok_or("invalid instance lifetime arguments")?
        .take(callable.parameters as usize)
        .enumerate()
    {
        let Argument::Lifetime(actual) = argument else {
            return Err("instance early argument is not a lifetime");
        };
        let Some(actual) = regions.universal_image(actual) else {
            continue;
        };
        let slot = if let Some(scheme) = scheme {
            if index < scheme.captures as usize {
                u16::try_from(index).map_err(|_| "too many captured instance lifetimes")?
            } else {
                scheme
                    .early
                    .get(index - scheme.captures as usize)
                    .ok_or("missing instance early lifetime slot")?
                    .1
            }
        } else {
            // Tuple constructors retain their nominal lifetime declaration order.
            u16::try_from(index).map_err(|_| "too many constructor lifetimes")?
        };
        connect(contract, slot, actual)?;
    }
    Ok(())
}

fn destructor_identities(
    facts: &Declarations,
    implementation: &crate::sema::destructors::Implementation,
    arguments: crate::types::GenericArgs,
    early: u32,
    regions: &Bound,
    contract: &mut Contract,
) -> Result<(), &'static str> {
    // Drop callables use nominal argument order. Coverage retains the inverse
    // mapping to original impl slots, including slots absent from the callable.
    for (slot, &region) in implementation.coverage.regions.iter().enumerate() {
        let Some((0, index)) = region.bound_parts() else {
            return Err("invalid destructor instance capture mapping");
        };
        if u32::from(index) >= early {
            continue;
        }
        let Some(Argument::Lifetime(actual)) = facts
            .types
            .arguments(arguments)
            .and_then(|mut args| args.nth(usize::from(index)))
        else {
            return Err("missing destructor instance lifetime argument");
        };
        if let Some(actual) = regions.universal_image(actual) {
            connect(
                contract,
                u16::try_from(slot).map_err(|_| "too many destructor capture slots")?,
                actual,
            )?;
        }
    }
    Ok(())
}

fn connect(contract: &mut Contract, slot: u16, actual: RegionId) -> Result<(), &'static str> {
    if u32::from(slot) >= contract.universals {
        return Err("instance early lifetime is outside its body binder");
    }
    if actual == RegionId::ERASED {
        return Ok(());
    }
    let formal = RegionId::bound(0, slot)?;
    if actual != formal {
        contract
            .assumptions
            .extend([(formal, actual), (actual, formal)]);
    }
    Ok(())
}

fn connect_inputs(
    facts: &Declarations,
    inputs: &Inputs,
    regions: &Bound,
    contract: &mut Contract,
) -> Result<(), &'static str> {
    if let Some(instance) = inputs.instance {
        early_identities(facts, instance, regions, contract)?;
    }
    for (index, &actual) in inputs.captures.iter().enumerate() {
        connect(
            contract,
            u16::try_from(index).map_err(|_| "too many inherited closure lifetimes")?,
            actual,
        )?;
    }
    if let Some(connections) = &inputs.connections {
        for &(slot, actual) in &connections.slots {
            if u32::from(slot) < connections.original {
                connect(contract, slot, actual)?;
            }
        }
        contract
            .obligations
            .extend(
                connections
                    .equalities
                    .iter()
                    .map(|&pair| crate::body::regions::Obligation {
                        source: contract.source.into(),
                        kind: Kind::Equality(pair),
                    }),
            );
    }
    Ok(())
}
