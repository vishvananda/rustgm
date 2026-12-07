//! Imported nominal fields prove their types after interpreting the declaration.
use crate::{
    body::{
        ir::{Body, Owner, Projection, ProjectionKind, Rvalue, ValueList},
        regions::{Contract, Proof},
    },
    sema::{
        members::{Selection, VariantId},
        model::Declarations,
    },
    support::{
        crates::MAX_BYTES,
        retained::{self, Growth},
    },
    types::{
        Kind, TypeId,
        parameters::{
            environment::Environment,
            predicates::{Bound, Predicate},
        },
    },
};
use std::sync::Arc;

pub(crate) fn prove(
    facts: &mut Declarations,
    body: &Body,
    contract: &Contract,
    environment: &Arc<Environment>,
    calls: Vec<super::remapped_call_results::CallResult>,
) -> Result<Option<Proof>, &'static str> {
    let mut goals = Vec::new();
    if matches!(body.owner, Owner::AsyncBody { .. }) {
        suspension_results(facts, body, &mut goals)?;
    }
    if crate::support::sealed::self_check() {
        collect_self_check_goals(facts, body, calls, &mut goals)?;
    }
    if goals.is_empty() {
        return Ok(None);
    }
    let first = crate::body::dispatch::imported_region_frontier(facts, contract)?;
    let proof = crate::sema::compiler_items::prove_body_requirements(
        facts,
        Some(Arc::clone(environment)),
        contract.universals,
        first,
        goals.into_iter(),
    )?;
    Ok((!proof.is_empty()).then(|| Proof::new(body.source, proof)))
}

fn collect_self_check_goals(
    facts: &mut Declarations,
    body: &Body,
    calls: Vec<super::remapped_call_results::CallResult>,
    goals: &mut Vec<Predicate>,
) -> Result<(), &'static str> {
    facts.body_work.canonical_steps = facts
        .body_work
        .canonical_steps
        .saturating_add(body.projections.len());
    for projection in &body.projections {
        let ProjectionKind::Field(Selection::Nominal(field)) = projection.kind else {
            continue;
        };
        let declared = field_type(facts, body, projection, field)?;
        add_goal(goals, declared, projection.ty)?;
    }
    facts.body_work.canonical_steps = facts
        .body_work
        .canonical_steps
        .saturating_add(body.values.len());
    for value in &body.values {
        if let Rvalue::Aggregate { variant, fields } = value.kind {
            aggregate_goals(facts, body, value.ty, variant, fields, goals)?;
        }
    }
    for call in calls {
        let (declared, actual) = call.open(facts)?;
        add_goal(goals, declared, actual)?;
    }
    Ok(())
}

fn suspension_results(
    facts: &mut Declarations,
    body: &Body,
    goals: &mut Vec<Predicate>,
) -> Result<(), &'static str> {
    facts.body_work.canonical_steps = facts
        .body_work
        .canonical_steps
        .saturating_add(body.values.len());
    for value in &body.values {
        let Rvalue::Await {
            poll, signature, ..
        } = value.kind
        else {
            continue;
        };
        let Some(Kind::FunctionItem {
            signature: declared,
            ..
        }) = body
            .values
            .get(poll.0 as usize)
            .and_then(|operand| facts.types.kind(operand.ty))
        else {
            return Err("source await lost its instantiated poll declaration");
        };
        let Some(Kind::Function { result: actual, .. }) = facts.types.kind(signature) else {
            return Err("source await lost its opened poll signature");
        };
        let Some(Kind::Function {
            result: declared, ..
        }) = facts.types.kind(declared)
        else {
            return Err("source await lost its declared poll result");
        };
        // Poll's result depends on Self::Output and cannot use the late
        // receiver or Context regions of this invocation.
        add_goal(goals, declared, actual)?;
    }
    Ok(())
}

fn add_goal(
    goals: &mut Vec<Predicate>,
    declared: TypeId,
    actual: TypeId,
) -> Result<(), &'static str> {
    if declared != actual {
        let growth = Growth::vector::<Predicate>(goals.len(), goals.capacity(), 1);
        if retained::vector(goals).saturating_add(growth.bytes) > MAX_BYTES {
            return Err("source field relation storage budget exceeded");
        }
        goals
            .try_reserve(1)
            .map_err(|_| "source field relation allocation failed")?;
        goals.push(Predicate {
            ty: declared,
            bound: Bound::ProjectionEqual(actual),
        });
    }
    Ok(())
}

fn aggregate_goals(
    facts: &mut Declarations,
    body: &Body,
    ty: TypeId,
    variant: Option<VariantId>,
    fields: ValueList,
    goals: &mut Vec<Predicate>,
) -> Result<(), &'static str> {
    let Some(Kind::Adt(owner, _)) = facts.types.kind(ty) else {
        return Ok(());
    };
    let variant = if let Some(variant) = variant {
        let declared = facts
            .members
            .variants
            .get(variant.0 as usize)
            .filter(|entry| entry.owner == owner)
            .ok_or("source aggregate proof changed its actual variant owner")?;
        declared.ordinal as usize
    } else {
        0
    };
    facts.aggregates.instantiate_storage(&mut facts.types, ty)?;
    let declared = facts
        .aggregates
        .raw_shape(&facts.types, ty)?
        .variant(variant)
        .and_then(|variant| facts.types.list(variant.fields))
        .ok_or("source aggregate proof has no actual declared fields")?;
    let actual = body
        .arguments
        .get(fields.start as usize..fields.end as usize)
        .filter(|actual| actual.len() == declared.len())
        .ok_or("source aggregate proof changed its complete field count")?;
    facts.body_work.canonical_steps = facts
        .body_work
        .canonical_steps
        .saturating_add(declared.len());
    for (&declared, &value) in declared.iter().zip(actual) {
        let actual = body
            .values
            .get(value.0 as usize)
            .ok_or("source aggregate proof has no actual field value")?
            .ty;
        add_goal(goals, declared, actual)?;
    }
    Ok(())
}

fn field_type(
    facts: &mut Declarations,
    body: &Body,
    projection: &Projection,
    field: crate::sema::members::FieldId,
) -> Result<TypeId, &'static str> {
    let base = body
        .place_type(projection.base)
        .ok_or("source field proof has no actual base type")?;
    let identity = facts
        .members
        .identity(field)
        .ok_or("source field proof has no actual member identity")?;
    if !matches!(facts.types.kind(base), Some(Kind::Adt(item, _)) if item.0 == identity.owner.0) {
        return Err("source field proof changed its actual nominal owner");
    }
    facts
        .aggregates
        .instantiate_storage(&mut facts.types, base)?;
    facts
        .aggregates
        .raw_shape(&facts.types, base)?
        .variant(identity.variant as usize)
        .and_then(|variant| facts.types.list(variant.fields))
        .and_then(|fields| fields.get(identity.field as usize))
        .copied()
        .ok_or("source field proof lost its actual field declaration")
}

/// A freshly rebuilt body needs actual storage before inspecting drops and
/// promotion. Its fields can contain projections absent from the nominal type.
pub(super) fn prepare_storage(
    facts: &mut Declarations,
    body: &Body,
    mut preparation: Option<&mut (dyn crate::sema::dispatch::Preparation + '_)>,
) -> Result<(), String> {
    let mut work = 0;
    let mut seen = crate::support::hash::HashSet::default();
    let mut prepare = |ty| {
        if !seen.insert(ty) {
            return Ok(ty);
        }
        prepare_type(facts, ty, &mut work, preparation.as_deref_mut())
    };
    let result = (|| {
        for ty in std::iter::once(body.result)
            .chain(body.locals.iter().map(|local| local.ty))
            .chain(body.values.iter().map(|value| value.ty))
            .chain(body.projections.iter().map(|projection| projection.ty))
        {
            prepare(ty)?;
        }
        for value in &body.values {
            if let crate::body::ir::Rvalue::Unsize { conversion, .. } = value.kind {
                let _ = conversion.try_map(&mut prepare)?;
            }
        }
        Ok(())
    })();
    facts.body_work.canonical_steps = facts.body_work.canonical_steps.saturating_add(work);
    result
}

fn prepare_type(
    facts: &mut Declarations,
    ty: TypeId,
    work: &mut usize,
    preparation: Option<&mut (dyn crate::sema::dispatch::Preparation + '_)>,
) -> Result<TypeId, String> {
    facts.aggregates.prepare(&mut facts.types, ty)?;
    if facts.types.contains_projections(ty) == Some(true)
        || !facts.aggregates.has_projected_templates()
        || facts
            .stored_fields
            .as_ref()
            .is_some_and(|registry| registry.contains_projection(ty).is_some())
    {
        return Ok(ty);
    }
    if facts.types.contains_parameters(ty) == Some(false) {
        facts.in_imported_body(true, |facts| {
            crate::sema::stored_fields::prepare_body_storage_with(facts, ty, work, preparation)
        })?;
    } else {
        let _ = facts.in_imported_body(true, |facts| {
            crate::sema::stored_fields::prepare_premise_free_with(facts, ty, work, preparation)
        });
    }
    Ok(ty)
}
