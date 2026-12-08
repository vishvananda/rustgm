//! Refine possible frame destruction with the original body's checked Copy facts.
use crate::{
    body::templates::Template,
    borrow::regions,
    sema::model::Declarations,
    types::{Kind, TypeId, destruction::NeedsDrop},
};

pub(super) fn cleanup_free(
    facts: &Declarations,
    template: &Template,
    regions: &regions::Body,
) -> Result<bool, &'static str> {
    let drops = &template.destruction;
    if !drops.locals.contains(&true)
        && !drops.values.contains(&true)
        && !drops.projections.contains(&true)
    {
        return Ok(true);
    }
    types_cleanup_free(facts, template, regions, candidates(template))
}

pub(super) fn types_cleanup_free(
    facts: &Declarations,
    template: &Template,
    regions: &regions::Body,
    candidates: impl Iterator<Item = TypeId>,
) -> Result<bool, &'static str> {
    let body = &template.body;
    let implementations = facts.destructors.implementations();
    let count = body.locals.len() + body.values.len() + body.projections.len();
    facts.charge_caller_inputs(count.saturating_add(implementations.len()), 0)?;
    let mut needed = NeedsDrop::in_environment(
        implementations.iter().map(|drop| drop.item),
        std::sync::Arc::clone(&template.environment),
    );
    // Template candidates precede body-local source Copy selection. Use the
    // completed proof and preserve every remaining cleanup requirement.
    if let Some(requirements) = regions.builtins.as_deref() {
        requirements.settle_copied(body, &mut needed)?;
    }
    for ty in candidates {
        if needed.settle_cleanup_free_child(&facts.types, &facts.aggregates, ty)? {
            continue;
        }
        let storage = sealed_generator_storage(facts, ty).unwrap_or(ty);
        if needed.demand(&facts.types, &facts.aggregates, storage)? {
            facts.charge_caller_inputs(needed.steps, 0)?;
            return Ok(false);
        }
    }
    facts.charge_caller_inputs(needed.steps, 0)?;
    Ok(true)
}

pub(super) fn candidates(template: &Template) -> impl Iterator<Item = TypeId> + '_ {
    let body = &template.body;
    let drops = &template.destruction;
    body.locals
        .iter()
        .map(|local| local.ty)
        .zip(&drops.locals)
        .chain(body.values.iter().map(|value| value.ty).zip(&drops.values))
        .chain(
            body.projections
                .iter()
                .map(|projection| projection.ty)
                .zip(&drops.projections),
        )
        .filter_map(|(ty, &candidate)| candidate.then_some(ty))
}

fn sealed_generator_storage(facts: &Declarations, ty: TypeId) -> Option<TypeId> {
    let generator = facts.generated_resumable(ty)?;
    if let Ok(shape) = facts.types.storage_head(ty) {
        return Some(shape);
    }
    // A checked generic family already has a sealed symbolic shape. A concrete
    // application still needs its exact substituted storage, never this fallback.
    let Kind::Opaque(identity, _) = facts.types.kind(ty)? else {
        return None;
    };
    if generator.result != ty {
        return None;
    }
    facts.opaques.declarations.get(&identity)?.hidden
}
