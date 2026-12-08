//! Refine possible frame destruction with the original body's checked Copy facts.
use crate::{
    body::templates::Template, borrow::regions, sema::model::Declarations,
    types::destruction::NeedsDrop,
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
    let Some(requirements) = regions.builtins.as_deref() else {
        return Ok(false);
    };
    let body = &template.body;
    let candidates = body
        .locals
        .iter()
        .map(|local| local.ty)
        .zip(&drops.locals)
        .chain(body.values.iter().map(|value| value.ty).zip(&drops.values))
        .chain(
            body.projections
                .iter()
                .map(|projection| projection.ty)
                .zip(&drops.projections),
        );
    let implementations = facts.destructors.implementations();
    let count = body.locals.len() + body.values.len() + body.projections.len();
    facts.charge_caller_inputs(count.saturating_add(implementations.len()), 0)?;
    let mut needed = NeedsDrop::in_environment(
        implementations.iter().map(|drop| drop.item),
        std::sync::Arc::clone(&template.environment),
    );
    // Template candidates precede body-local source Copy selection. Use the
    // completed proof and preserve every remaining cleanup requirement.
    requirements.settle_copied(body, &mut needed)?;
    for (ty, &candidate) in candidates {
        if candidate
            && !needed.settle_cleanup_free_child(&facts.types, &facts.aggregates, ty)?
            && needed.demand(&facts.types, &facts.aggregates, ty)?
        {
            facts.charge_caller_inputs(needed.steps, 0)?;
            return Ok(false);
        }
    }
    facts.charge_caller_inputs(needed.steps, 0)?;
    Ok(true)
}
