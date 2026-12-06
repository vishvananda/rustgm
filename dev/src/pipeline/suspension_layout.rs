//! Publish storage for the converted future and the checked live places.
use crate::{
    body::{
        ir::{LocalKind, Place, Rvalue},
        templates::Template,
    },
    borrow::{liveness::suspension::Await, regions},
    sema::model::Declarations,
    types::{Kind, TypeId, arena::Identity, destruction::NeedsDrop, opaque::OpaqueId},
};

pub(super) fn seal(
    facts: &mut Declarations,
    template: &Template,
    identity: OpaqueId,
    future: TypeId,
    arena: &Identity,
    regions: &regions::Body,
    awaits: &[Await],
) -> Result<(), &'static str> {
    if awaits.is_empty() {
        if needs_checked_capture_frame(facts, template, future, regions)? {
            facts.types.seal_suspension_frame(future, arena, &[], 0)?;
        } else {
            facts.types.seal_capture_frame(identity, arena)?;
        }
    } else {
        let Some(fields) = suspending_fields(facts, template, future, regions, awaits)? else {
            return Ok(());
        };
        facts
            .types
            .seal_suspension_frame(future, arena, &fields, awaits.len())?;
    }
    facts.wake_opaque_applications(identity)
}

fn needs_checked_capture_frame(
    facts: &Declarations,
    template: &Template,
    future: TypeId,
    regions: &regions::Body,
) -> Result<bool, &'static str> {
    let types = &facts.types;
    let Some(Kind::Future {
        identity,
        arguments,
    }) = types.kind(future)
    else {
        return Err("capture frame requires its authored future application");
    };
    let application = types.future_application(identity, arguments)?;
    let captures = types
        .list(application.captures)
        .ok_or("capture frame lost its authored captures")?;
    if !captures.iter().any(|&ty| {
        matches!(
            types.kind(ty),
            Some(Kind::Adt(..) | Kind::Tuple(_) | Kind::Array { .. })
        )
    }) || !captures.iter().all(|&ty| {
        frame_field(facts, ty)
            && types.contains_parameters(ty) == Some(false)
            && types.contains_regions(ty) == Some(false)
    }) {
        return Ok(false);
    }
    cleanup_free(facts, template, regions)
}

fn suspending_fields(
    facts: &Declarations,
    template: &Template,
    future: TypeId,
    regions: &regions::Body,
    awaits: &[Await],
) -> Result<Option<Vec<TypeId>>, &'static str> {
    let body = &template.body;
    // Until cancellation and pinned loans have a frame representation, the
    // live-use set is sufficient only when no storage can survive just for
    // cleanup or as the referent of an interior address.
    let Some(Kind::Future {
        identity,
        arguments,
    }) = facts.types.kind(future)
    else {
        return Err("suspension frame lost its actual authored future");
    };
    if facts
        .types
        .arguments(arguments)
        .ok_or("suspension frame lost its defining arguments")?
        .any(|arg| matches!(arg, crate::types::arguments::Argument::Lifetime(_)))
    {
        return Ok(None);
    }
    let application = facts.types.future_application(identity, arguments)?;
    let captures = facts
        .types
        .list(application.captures)
        .ok_or("suspension frame lost its authored captures")?;
    if captures.iter().any(|&capture| !frame_field(facts, capture))
        || !cleanup_free(facts, template, regions)?
        || body.values.iter().any(|value| {
            matches!(
                value.kind,
                Rvalue::Address(_) | Rvalue::Borrow { .. } | Rvalue::Reborrow { .. }
            )
        })
    {
        return Ok(None);
    }
    let count = awaits.iter().fold(0_usize, |count, await_point| {
        count
            .saturating_add(1)
            .saturating_add(await_point.live_after.len())
    });
    facts.charge_caller_inputs(count, count.saturating_mul(size_of::<TypeId>()))?;
    let mut fields = Vec::with_capacity(count);
    for place in awaits.iter().flat_map(Await::frame_values) {
        match place {
            Place::Projection(_) | Place::Static(_) => return Ok(None),
            Place::Local(id) if matches!(body.locals[id.0 as usize].kind, LocalKind::Guard(_)) => {
                return Ok(None);
            }
            Place::Local(_) | Place::Temporary(_) => {}
        }
        let ty = body
            .place_type(place)
            .ok_or("suspension frame lost its checked field type")?;
        if !frame_field(facts, ty) {
            return Ok(None);
        }
        fields.push(ty);
    }
    Ok(Some(fields))
}

fn cleanup_free(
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

fn frame_field(facts: &Declarations, ty: TypeId) -> bool {
    facts.types.contains_projections(ty) == Some(false) && facts.types.is_sized(ty) == Some(true)
}
