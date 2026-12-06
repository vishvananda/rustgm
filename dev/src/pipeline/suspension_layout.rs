//! Publish storage for the converted future and the checked live places.
use crate::{
    body::{
        ir::{LocalKind, Place, Rvalue},
        templates::Template,
    },
    borrow::liveness::suspension::Await,
    sema::model::Declarations,
    types::{Kind, TypeId, arena::Identity, opaque::OpaqueId},
};

pub(super) fn seal(
    facts: &mut Declarations,
    template: &Template,
    identity: OpaqueId,
    future: TypeId,
    arena: &Identity,
    awaits: &[Await],
) -> Result<(), &'static str> {
    if awaits.is_empty() {
        facts.types.seal_capture_frame(identity, arena)?;
    } else {
        let Some(fields) = suspending_fields(facts, template, future, awaits)? else {
            return Ok(());
        };
        facts.types.seal_suspension_frame(future, arena, &fields)?;
    }
    facts.wake_opaque_applications(identity)
}

fn suspending_fields(
    facts: &Declarations,
    template: &Template,
    future: TypeId,
    awaits: &[Await],
) -> Result<Option<Vec<TypeId>>, &'static str> {
    let body = &template.body;
    let drops = &template.destruction;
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
    if captures
        .iter()
        .any(|&capture| !closed_field(facts, capture))
        || awaits.len() > usize::from(u8::MAX - 2)
        || drops.locals.contains(&true)
        || drops.values.contains(&true)
        || drops.projections.contains(&true)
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
        if !closed_field(facts, ty) {
            return Ok(None);
        }
        fields.push(ty);
    }
    Ok(Some(fields))
}

fn closed_field(facts: &Declarations, ty: TypeId) -> bool {
    facts.types.contains_parameters(ty) == Some(false)
        && facts.types.contains_projections(ty) == Some(false)
        && facts.types.is_sized(ty) == Some(true)
}
