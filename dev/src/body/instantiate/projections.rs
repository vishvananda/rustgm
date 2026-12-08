//! Concrete projection results retain their selection debts in the instance contract.
mod assumptions;
mod debts;
mod term_debts;
use crate::{
    body::{
        ir::{Body, Rvalue},
        regions::{Contract, Kind},
    },
    sema::{
        model::Declarations,
        projections::{self, Concrete},
    },
    types::{
        TypeId,
        lifetime_proof::{Obligations, ScopeId},
    },
};

pub(super) fn needs_clause_normalization(
    facts: &Declarations,
    contract: &Contract,
) -> Result<bool, &'static str> {
    if contract.builtins.as_ref().is_some_and(|pending| {
        pending
            .predicates
            .iter()
            .any(|(_, p)| facts.types.contains_projections(p.ty) == Some(true))
    }) {
        return Ok(true);
    }
    for obligation in &contract.obligations {
        if let Kind::ScopedWellFormed { ty, .. } = obligation.kind
            && facts.types.contains_projections(ty) == Some(true)
        {
            return Ok(true);
        }
    }
    for &clause in &contract.type_assumptions {
        if let crate::types::parameters::clauses::Clause::ForAll(id) = clause {
            let value = facts
                .types
                .quantified(id)
                .ok_or("invalid instance caller clause")?;
            if facts.types.contains_projections(value.predicate.ty) == Some(true) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Nominal fields can contain projections absent from the nominal's own arguments.
pub(super) fn needs_field_normalization(
    facts: &Declarations,
    body: &Body,
) -> Result<bool, &'static str> {
    use crate::types::{Kind as Type, arguments::Argument};
    if !facts.aggregates.has_projected_templates() {
        return Ok(false);
    }
    let mut work = std::iter::once(body.result)
        .chain(body.locals.iter().map(|local| local.ty))
        .chain(body.values.iter().map(|value| value.ty))
        .chain(body.projections.iter().map(|projection| projection.ty))
        .collect::<Vec<_>>();
    let mut seen = crate::support::hash::HashSet::default();
    let mut steps = 0_usize;
    while let Some(ty) = work.pop() {
        steps = steps.saturating_add(1);
        if steps.saturating_add(work.len()) > 1_000_000 {
            return Err("instance storage dependency work budget exceeded");
        }
        if !seen.insert(ty) {
            continue;
        }
        if let Some(projected) = facts
            .stored_fields
            .as_ref()
            .and_then(|fields| fields.contains_projection(ty))
        {
            if projected {
                return Ok(true);
            }
            continue;
        }
        match facts
            .types
            .kind(ty)
            .ok_or("invalid instance storage dependency")?
        {
            Type::Adt(_, arguments) => {
                if facts.aggregates.has_projected_fields(ty) {
                    return Ok(true);
                }
                for variant in facts.aggregates.raw_shape(&facts.types, ty)?.variants() {
                    work.extend_from_slice(
                        facts
                            .types
                            .list(variant.fields)
                            .ok_or("missing instance storage fields")?,
                    );
                }
                work.extend(
                    facts
                        .types
                        .arguments(arguments)
                        .ok_or("missing instance storage arguments")?
                        .filter_map(|argument| match argument {
                            Argument::Type(ty) => Some(ty),
                            _ => None,
                        }),
                );
            }
            Type::Tuple(list) => work.extend_from_slice(
                facts
                    .types
                    .list(list)
                    .ok_or("missing instance storage tuple")?,
            ),
            Type::Closure { environment, .. } => work.push(environment),
            Type::Array { element, .. }
            | Type::ArrayTerm { element, .. }
            | Type::Slice(element) => work.push(element),
            _ => {}
        }
    }
    Ok(false)
}

pub(super) fn normalize(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
    comparison: Option<(TypeId, TypeId)>,
) -> Result<(), &'static str> {
    normalize_with_owner(facts, body, contract, comparison, None).map(|_| ())
}

pub(super) fn normalize_with_owner(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
    comparison: Option<(TypeId, TypeId)>,
    owner: Option<&mut super::allocated_owners::Operation>,
) -> Result<u32, &'static str> {
    facts.in_imported_body(body.source.source().is_none(), |facts| {
        normalize_with_owner_inner(facts, body, contract, comparison, owner)
    })
}

fn normalize_with_owner_inner(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
    comparison: Option<(TypeId, TypeId)>,
    mut owner: Option<&mut super::allocated_owners::Operation>,
) -> Result<u32, &'static str> {
    body.require_value_reborrow_context(&facts.types)?;
    let first = owner
        .as_ref()
        .map_or_else(|| first_region(contract), |owner| Ok(owner.first()))?;
    let mut proof = Obligations::new(first);
    let mut session = projections::concrete(&mut proof, ScopeId::ROOT)?;
    let mut storage = crate::sema::stored_fields::Preparation::default();
    if let Some((expected, actual)) = comparison {
        let expected = session.normalize(facts, expected)?.0;
        let actual = session.normalize(facts, actual)?.0;
        if expected != actual && !same_rigid_signature(&facts.types, expected, actual)? {
            return Err("instance signature differs from normalized template");
        }
    }
    body.result = ty(facts, &mut session, &mut storage, body.result)?;
    for local in &mut body.locals {
        local.ty = ty(facts, &mut session, &mut storage, local.ty)?;
    }
    for projection in &mut body.projections {
        projection.ty = ty(facts, &mut session, &mut storage, projection.ty)?;
    }
    for value in &mut body.values {
        value.ty = ty(facts, &mut session, &mut storage, value.ty)?;
        if let Rvalue::Intrinsic { instance, .. } = &mut value.kind {
            let actual = ty(facts, &mut session, &mut storage, instance.ty())?;
            *instance = crate::types::instance::Instance::new(&facts.types, actual)?;
        }
        if let Rvalue::Call { signature, .. }
        | Rvalue::Invoke { signature, .. }
        | Rvalue::Await { signature, .. } = &mut value.kind
        {
            // Call arguments already inhabit the caller's proof scope. Their
            // empty ABI record must not introduce another lifetime binder.
            let normalized = body_signature(facts, &mut session, *signature)?;
            *signature = ty(facts, &mut session, &mut storage, normalized)?;
        }
        if let Rvalue::Unsize { conversion, .. } = &mut value.kind {
            *conversion = conversion
                .try_map(|input| ty(facts, &mut session, &mut storage, input))?
                .resolved(&facts.types)?;
        }
    }
    body.map_nominal_inputs(|input| ty(facts, &mut session, &mut storage, input))?;
    body.validate_nominal_inputs(facts)?;
    // A normalized callee takes its recorded caller site with it.
    body.specialize_caller_inputs(facts)?;
    let scoped_terms = rewrite_contract(facts, contract, &mut session)?;
    assumptions::normalize(facts, contract, &mut proof)?;
    let mut evidence = crate::body::regions::Proof::new(body.source, proof);
    if scoped_terms {
        term_debts::normalize(facts, contract, &mut evidence)?;
    }
    let next = evidence.proof.regions.end;
    if !evidence.proof.is_empty() {
        let index = contract.proofs.len();
        contract.proofs.push(evidence);
        if let Some(owner) = owner.as_deref_mut() {
            owner.record(index, &contract.proofs[index], first..next)?;
        }
    }
    debts::normalize_with_owner(facts, contract, next, owner).map(|(_, next)| next)
}

/// A caller names a projected result at its own lifetimes. A where-clause
/// equality, as `I::Item: IntoIterator<IntoIter = U>` in core's
/// `FlattenCompat<I, U>`, relates two lifetimes of the caller instance that
/// the template's normal form names once, and a caller's own selection of
/// `I::Item` may name a lifetime the subject relates to only by equation.
/// Instances are region-erased and the template's proof holds for every
/// choice of its lifetimes, so the two views must agree in rigid shape and
/// binders; the instance keeps the template's normal form, and the caller's
/// lifetime relations stay its own proof.
fn same_rigid_signature(
    types: &crate::types::Store,
    expected: TypeId,
    actual: TypeId,
) -> Result<bool, &'static str> {
    use crate::types::region_graph::Error;
    crate::types::structural::Normalized::<false>::new(types)
        .matches(actual, expected)
        .map_err(|error| match error {
            Error::Budget => "instance signature comparison work budget exceeded",
            _ => "invalid instance signature identity",
        })
}

pub(super) fn first_region(contract: &Contract) -> Result<u32, &'static str> {
    contract
        .obligations
        .iter()
        .filter_map(|obligation| {
            if let Kind::Variable { id, .. } = obligation.kind {
                Some(id.0)
            } else {
                None
            }
        })
        .chain(
            contract
                .proofs
                .iter()
                .map(|evidence| evidence.proof.regions.end.saturating_sub(1)),
        )
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or("instance projection region identity space exhausted")
}

fn ty(
    facts: &mut Declarations,
    session: &mut Concrete<'_>,
    storage: &mut crate::sema::stored_fields::Preparation,
    original: TypeId,
) -> Result<TypeId, &'static str> {
    let result = session.normalize(facts, original)?.0;
    if facts.types.contains_projections(result) != Some(false) {
        return Err("concrete instance retains an associated projection");
    }
    if facts.aggregates.has_projected_templates() {
        storage.prepare(facts, result, session)?;
    } else {
        facts.aggregates.prepare(&mut facts.types, result)?;
    }
    Ok(result)
}

fn rewrite_contract(
    facts: &mut Declarations,
    contract: &mut Contract,
    session: &mut Concrete<'_>,
) -> Result<bool, &'static str> {
    if let Some(signature) = &mut contract.signature {
        // This binder is the body's existing universal scope, not a fresh
        // nested callable scope. Its parameter/result roots live at ROOT.
        *signature = body_signature(facts, session, *signature)?;
    }
    for clause in &mut contract.type_assumptions {
        if let crate::types::parameters::clauses::Clause::Predicate(predicate) = clause {
            predicate.ty = session.normalize(facts, predicate.ty)?.0;
        }
    }
    let mut scoped_terms = false;
    if let Some(pending) = &mut contract.builtins {
        for (_, predicate) in &mut std::sync::Arc::make_mut(pending).predicates {
            predicate.ty = session.normalize(facts, predicate.ty)?.0;
            facts.aggregates.prepare(&mut facts.types, predicate.ty)?;
        }
    }
    for obligation in &mut contract.obligations {
        match &mut obligation.kind {
            Kind::Coercion {
                actual, expected, ..
            } => {
                *actual = session.normalize(facts, *actual)?.0;
                *expected = session.normalize(facts, *expected)?.0;
            }
            Kind::ScopedWellFormed { ty, .. } => {
                scoped_terms |= facts.types.contains_projections(*ty) == Some(true);
            }
            Kind::WellFormed(ty) | Kind::TypeOutlives { ty, .. } => {
                *ty = session.normalize(facts, *ty)?.0;
            }
            _ => {}
        }
    }
    Ok(scoped_terms)
}

/// The signature names an existing body scope; nested callable children retain
/// their own binders through the ordinary type normalizer.
fn body_signature(
    facts: &mut Declarations,
    session: &mut Concrete<'_>,
    signature: TypeId,
) -> Result<TypeId, &'static str> {
    let Some(crate::types::Kind::Function {
        bound_regions,
        parameters,
        result,
        unsafe_,
        convention,
    }) = facts.types.kind(signature)
    else {
        return Err("instance contract has no function signature");
    };
    if facts.types.contains_projections(signature) == Some(false) {
        return Ok(signature);
    }
    let parameters = facts
        .types
        .list(parameters)
        .ok_or("invalid instance contract parameters")?
        .to_vec();
    let mut normalized = Vec::with_capacity(parameters.len());
    for parameter in parameters {
        normalized.push(session.normalize(facts, parameter)?.0);
    }
    let result = session.normalize(facts, result)?.0;
    let parameters = facts.types.intern_list(&normalized)?;
    facts.types.intern(crate::types::Kind::Function {
        bound_regions,
        parameters,
        result,
        unsafe_,
        convention,
    })
}
