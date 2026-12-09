//! Publish storage for the converted future and the checked live places.
use super::super::frame_cleanup::types_cleanup_free;
use crate::{
    body::{
        coroutines::suspended_borrow_roots,
        ir::{LocalKind, Place, Rvalue},
        templates::Template,
    },
    borrow::{liveness::suspension::Await, regions},
    sema::model::Declarations,
    types::{Kind, TypeId, arena::Identity, opaque::OpaqueId},
};

pub(super) fn seal(
    facts: &mut Declarations,
    template: &Template,
    identity: OpaqueId,
    future: TypeId,
    arena: &Identity,
    regions: &regions::Body,
    (awaits, owners): (&[Await], &[TypeId]),
) -> Result<(), &'static str> {
    if awaits.is_empty() {
        let checked = needs_checked_capture_frame(facts, template, future, regions)?;
        facts.types.seal_capture_frame(identity, arena, checked)?;
    } else {
        let Some(fields) = suspending_fields(facts, template, future, awaits)? else {
            return Ok(());
        };
        let cleanup = if template.destruction.is_empty() {
            false
        } else {
            let captures = future_captures(facts, future)?;
            !types_cleanup_free(
                facts,
                template,
                regions,
                fields.iter().chain(captures).chain(owners).copied(),
            )?
        };
        if cleanup && !whole_state_cleanup(facts, template, awaits) {
            return Ok(());
        }
        facts
            .types
            .seal_suspension_frame(future, arena, &fields, awaits.len(), cleanup)?;
    }
    facts.wake_opaque_applications(identity)
}

fn whole_state_cleanup(facts: &Declarations, template: &Template, awaits: &[Await]) -> bool {
    use crate::body::coroutines::CancellationOwner;
    // Unwind and conditional cleanup require a state-specific continuation and
    // saved initialization flags, respectively. They do not use this whole-owner path.
    facts.panic_strategy == crate::support::runtime_checks::PanicStrategy::Abort
        && template
            .body
            .locals
            .iter()
            .zip(&template.destruction.locals)
            .take_while(|(local, _)| matches!(local.kind, LocalKind::Parameter(_)))
            .filter(|&(_, &needs_cleanup)| needs_cleanup)
            .take(2)
            .count()
            <= 1
        && awaits
            .iter()
            .flat_map(|point| &point.cancellation)
            .all(|owner| matches!(owner, CancellationOwner::Whole(Place::Local(_))))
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
    if !types.requires_checked_capture_layout(captures) && template.destruction.is_empty() {
        return Ok(false);
    }
    types_cleanup_free(facts, template, regions, captures.iter().copied())
}

fn suspending_fields(
    facts: &Declarations,
    template: &Template,
    future: TypeId,
    awaits: &[Await],
) -> Result<Option<Vec<TypeId>>, &'static str> {
    let body = &template.body;
    // Until cancellation and pinned loans have a frame representation, the
    // live-use set is sufficient only when no storage can survive just for
    // cleanup or as the referent of an interior address.
    // An external borrowed input can cross a poll without moving its referent.
    // Keep its actual lifetime in the application-dependent storage types.
    // The local-address check below still rejects moving an interior referent.
    let captures = future_captures(facts, future)?;
    if captures.iter().any(|&capture| !frame_field(facts, capture)) {
        return Ok(None);
    }
    if body.values.iter().any(|value| {
        matches!(
            value.kind,
            Rvalue::Address(_) | Rvalue::Borrow { .. } | Rvalue::Reborrow { .. }
        )
    }) {
        let work = body.locals.len()
            + body.projections.len()
            + body.blocks.len()
            + body.statements.len()
            + body.values.len();
        let bytes = (body.locals.len() + body.projections.len())
            .saturating_mul(2 * size_of::<u32>())
            .saturating_add(body.blocks.len().saturating_mul(4 * size_of::<usize>()));
        facts.charge_caller_inputs(work.saturating_mul(2), bytes)?;
        if !suspended_borrow_roots(body, awaits)?.is_some_and(|roots| roots.is_empty()) {
            return Ok(None);
        }
    }
    let count = awaits.iter().fold(0_usize, |count, await_point| {
        count
            .saturating_add(1)
            .saturating_add(await_point.spill_count())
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

fn future_captures(facts: &Declarations, future: TypeId) -> Result<&[TypeId], &'static str> {
    let Some(Kind::Future {
        identity,
        arguments,
    }) = facts.types.kind(future)
    else {
        return Err("suspension frame lost its actual authored future");
    };
    let application = facts.types.future_application(identity, arguments)?;
    facts
        .types
        .list(application.captures)
        .ok_or("suspension frame lost its authored captures")
}

fn frame_field(facts: &Declarations, ty: TypeId) -> bool {
    facts.types.contains_projections(ty) == Some(false) && facts.types.is_sized(ty) == Some(true)
}
