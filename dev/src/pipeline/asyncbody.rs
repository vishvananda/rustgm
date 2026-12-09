//! Checked source families select one transient async application, never executable code.
use crate::{
    body::{coroutines, instantiate::FutureApplication},
    borrow::templates::Checked,
    resolve::expansion::Report,
    sema::model::Declarations,
    support::hash::HashSet,
    types::{Kind, TypeId, arena::Identity, opaque::OpaqueId},
};
#[path = "suspension_layout.rs"]
mod suspension_layout;

enum FrameStep {
    Visit(OpaqueId),
    Seal(OpaqueId),
}

/// Complete storage from the one actual checked family before immutable cleanup queries.
/// This supplies no generated constructor, poll/drop entry or native permission.
pub(crate) fn checked_future_storage(
    report: &Report,
    facts: &mut Declarations,
    checked: &Checked<'_>,
) -> Result<(), String> {
    // A completed batch without a deferred family publishes nothing here.
    // This is not global absence or permission to use an unchecked future.
    let Some(arena) = checked.existing_future_store(&facts.types)? else {
        return Ok(());
    };
    let (count, identities) = checked.async_body_identities();
    facts.charge_caller_inputs(count, 0)?;
    let mut work = Vec::new();
    for identity in identities {
        facts.charge_caller_inputs(1, 2 * size_of::<FrameStep>())?;
        work.push(FrameStep::Visit(identity));
    }
    if work.is_empty() {
        return Err("checked future storage lost its actual batch owner index".into());
    }
    let mut visited = HashSet::default();
    while let Some(step) = work.pop() {
        match step {
            FrameStep::Visit(identity) if visited.insert(identity) => {
                facts.charge_caller_inputs(1, 64 + size_of::<FrameStep>())?;
                work.push(FrameStep::Seal(identity));
                visit_children(facts, checked, identity, &mut work)?;
            }
            FrameStep::Visit(_) => {}
            FrameStep::Seal(identity) => {
                seal_checked_future(report, facts, checked, identity, arena)?;
            }
        }
    }
    facts.prepare_opaque_storage().map_err(String::from)
}

fn visit_children(
    facts: &Declarations,
    checked: &Checked<'_>,
    identity: OpaqueId,
    work: &mut Vec<FrameStep>,
) -> Result<(), &'static str> {
    let (template, _, _) = checked
        .async_body(identity)
        .ok_or("future storage requires its actual checked deferred original")?;
    let awaits = checked
        .await_points(identity)
        .ok_or("future frame lost its checked await points")?;
    facts.charge_caller_inputs(awaits.len(), 0)?;
    // A parent cannot publish storage for a pending child until that child's
    // own proof has closed its frame. Recursive by-value frames stay pending.
    for point in awaits {
        let child = template
            .body
            .values
            .get(point.future.0 as usize)
            .ok_or("future frame lost its actual converted child")?;
        if let Some(child) = facts.types.pending_child_frame(child.ty)
            && checked.async_body(child).is_some()
        {
            facts.charge_caller_inputs(0, 2 * size_of::<FrameStep>())?;
            work.push(FrameStep::Visit(child));
        }
    }
    Ok(())
}

fn seal_checked_future(
    report: &Report,
    facts: &mut Declarations,
    checked: &Checked<'_>,
    identity: OpaqueId,
    arena: &Identity,
) -> Result<(), &'static str> {
    let (template, original, regions) = checked
        .async_body(identity)
        .ok_or("future storage requires its actual checked deferred original")?;
    let owner = coroutines::original_template(facts, template, original)?;
    if regions.key != original.key || regions.source != template.body.source {
        return Err("future storage changed its actual checked source family");
    }
    let crate::body::ir::Owner::AsyncBody { future, .. } = template.body.owner else {
        return Err("future storage lost its actual deferred body");
    };
    if facts.types.pending_future_frame(future).is_some() && facts.compiler_async_drop_owner(owner)
    {
        facts.types.seal_compiler_cleanup_family(identity, arena)?;
        facts.wake_opaque_applications(identity)?;
    } else if facts.types.pending_future_frame(future).is_some() {
        let awaits = checked
            .await_points(identity)
            .ok_or("future frame lost its checked await points")?;
        let owners = checked
            .suspension_owners(template.body.key())
            .unwrap_or(&[]);
        if let Some(pinned) = checked.pinned_await_roots(identity) {
            suspension_layout::seal(
                facts,
                template,
                identity,
                future,
                arena,
                regions,
                (awaits, owners, pinned),
            )?;
        }
    }
    facts.infer_checked_async_future(owner, arena)?;
    facts.close_opaque_results(report, owner, &regions.hidden_regions)
}

/// Open the actual checked deferred body for this full future application.
/// This stage supplies no constructor, poll/drop entry, CFG or native permission.
/// # Errors
/// Rejects foreign/stale families, wrong owners/capture frames and failed input proofs.
pub fn future_application(
    report: &Report,
    facts: &mut Declarations,
    checked: &Checked<'_>,
    future: TypeId,
) -> Result<FutureApplication, String> {
    let Some(Kind::Future { identity, .. }) = facts.types.kind(future) else {
        return Err("async application requires its complete genuine future type".into());
    };
    let arena = checked.future_store(&facts.types)?;
    let (template, original, regions) = checked
        .async_body(identity)
        .ok_or("async application requires its actual checked deferred original")?;
    let definition = coroutines::original_template(facts, template, original)?;
    if regions.key != original.key || regions.source != template.body.source {
        return Err("async application changed its actual checked region owner".into());
    }
    facts.infer_checked_async_future(definition, arena)?;
    facts.close_opaque_results(report, definition, &regions.hidden_regions)?;
    facts.require_compiler_future_frame(future)?;
    if facts.checked_future_definition(future)? != definition {
        return Err("async application belongs to another actual checked function".into());
    }
    if facts.types.contains_parameters(future) != Some(false)
        || facts.types.contains_projections(future) != Some(false)
    {
        return Err("selected async application requires closed normalized captures".into());
    }
    crate::body::instantiate::future_application(facts, template, original, future)
}

/// A real scheduled poll consumes the checked application after its ordinary loan proof.
/// This finite profile supplies no caller premises for remaining formation requirements.
pub(crate) fn future_poll(
    report: &Report,
    facts: &mut Declarations,
    checked: &Checked<'_>,
    method: crate::sema::coroutine_methods::FutureMethod,
    prove: impl FnOnce(
        &mut Declarations,
        &crate::body::instantiate::Materialized,
    ) -> Result<
        (
            crate::borrow::incremental::Completed,
            crate::borrow::regions::Body,
        ),
        String,
    >,
) -> Result<coroutines::Constructed, String> {
    method.validate(facts)?;
    let Some(Kind::Future {
        identity,
        arguments,
    }) = facts.types.kind(method.key().future)
    else {
        return Err("poll requires its actual future type".into());
    };
    let awaits = checked
        .await_points(identity)
        .ok_or("poll lost its checked suspension points")?;
    let pinned = checked
        .pinned_await_roots(identity)
        .ok_or("poll requires its actual supported address roots")?;
    if !awaits.is_empty() && !facts.types.has_suspension_frame(method.key().future) {
        return Err("future poll requires lowering its checked suspension transitions".into());
    }
    facts.require_compiler_future_frame(method.key().future)?;
    if facts.types.compiler_cleanup_frame(method.key().future) == Some(true) {
        prepare_cleanup_children(facts, method.key().future)?;
        return Err("async cleanup frame requires its generated recursive poll".into());
    }
    let application = future_application(report, facts, checked, method.key().future)?;
    application.with_parts(
        facts,
        |facts, materialized| {
            let (completed, regions) = prove(facts, materialized)?;
            let environment = crate::borrow::Environment {
                types: &facts.types,
                definitions: &facts.aggregates,
                derives: &facts.derives,
                source_copy: facts.uses_source_copy(),
                copies: &mut facts.copies,
            };
            completed
                .consume_application(&environment, &materialized.body, &regions)
                .map_err(String::from)
        },
        |facts, materialized, frame| {
            let entry = method.execution(facts, frame, materialized.contract.universals)?;
            let guards = crate::sema::compiler_items::FutureGuards::prepare(
                report,
                facts,
                materialized.body.source.root_site(),
            )?;
            if awaits.is_empty()
                && !facts.types.has_checked_capture_frame(method.key().future)
                && arguments == crate::types::GenericArgs::EMPTY
                && coroutines::uses_scalar_poll(&facts.types, &materialized.body)
            {
                coroutines::poll_entry(facts, materialized, &entry, guards)
            } else {
                coroutines::cfg_poll_entry(facts, materialized, &entry, (awaits, pinned), guards)
            }
            .map_err(String::from)
        },
    )
}

fn prepare_cleanup_children(facts: &mut Declarations, future: TypeId) -> Result<(), &'static str> {
    let children = facts.types.compiler_cleanup_children(future)?;
    facts.charge_caller_inputs(children.len(), children.len().saturating_mul(64))?;
    // Repeated field paths share a selected ABI, never their runtime storage.
    let children = children.to_vec();
    let mut seen = HashSet::default();
    for child in children {
        if seen.insert(child) {
            crate::sema::coroutine_methods::FutureMethod::compiler_child(facts, child)?;
        }
    }
    Ok(())
}

/// Authenticate constructor readiness without materializing or running the deferred body.
pub(crate) fn future_constructor(
    report: &Report,
    facts: &mut Declarations,
    checked: &Checked<'_>,
    instance: crate::types::instance::Instance,
) -> Result<coroutines::Constructed, String> {
    let definition = crate::sema::coroutine_methods::constructor_definition(facts, instance)?
        .ok_or("future constructor demand has no actual async function")?;
    let actual = facts
        .authored_async_family(definition)?
        .ok_or("future constructor lost its actual source contract")?;
    let arena = checked.future_store(&facts.types)?;
    let (template, original, regions) = checked
        .async_body(actual.identity)
        .ok_or("future construction requires its actual checked deferred body")?;
    if coroutines::original_template(facts, template, original)? != definition
        || regions.key != original.key
        || regions.source != template.body.source
    {
        return Err("future construction changed its actual checked source family".into());
    }
    if facts.types.pending_future_frame(actual.future).is_some() {
        return Err(crate::types::future::PENDING_FRAME.into());
    }
    facts.infer_checked_async_future(definition, arena)?;
    facts.close_opaque_results(report, definition, &regions.hidden_regions)?;
    facts.prepare_opaque_storage()?;
    let Some(Kind::FunctionItem { signature, .. }) = facts.types.kind(instance.ty()) else {
        return Err("future constructor lost its actual selected item".into());
    };
    let Some(Kind::Function { result, .. }) = facts.types.kind(signature) else {
        return Err("future constructor lost its actual selected signature".into());
    };
    let future = facts.types.storage_head(result)?;
    if !matches!(facts.types.kind(future), Some(Kind::Future { identity, .. }) if identity == actual.identity)
    {
        return Err("future constructor changed its actual defining capture family".into());
    }
    facts.require_compiler_future_frame(future)?;
    facts.require_closed_future_formation(future)?;
    coroutines::constructor(facts, instance, future).map_err(String::from)
}

/// A cleanup demand selects the real checked family, never a source destructor Instance.
pub(crate) fn future_drop(
    report: &Report,
    facts: &mut Declarations,
    checked: &Checked<'_>,
    future: TypeId,
) -> Result<coroutines::Constructed, String> {
    let definition = facts.checked_future_definition(future)?;
    facts.require_compiler_future_frame(future)?;
    if facts.types.compiler_cleanup_frame(future) == Some(true) {
        return Err("async cleanup frame requires its generated recursive cancellation".into());
    }
    let Some(Kind::Future { identity, .. }) = facts.types.kind(future) else {
        return Err("future Drop requires its actual complete application".into());
    };
    let arena = checked.future_store(&facts.types)?;
    let (template, original, regions) = checked
        .async_body(identity)
        .ok_or("future Drop requires its actual checked deferred source family")?;
    if coroutines::original_template(facts, template, original)? != definition
        || regions.key != original.key
        || regions.source != template.body.source
    {
        return Err("future Drop changed its actual checked source family".into());
    }
    if facts.types.pending_future_frame(future).is_some() {
        return Err(crate::types::future::PENDING_FRAME.into());
    }
    facts.infer_checked_async_future(definition, arena)?;
    facts.close_opaque_results(report, definition, &regions.hidden_regions)?;
    facts.require_closed_future_formation(future)?;
    facts.prepare_opaque_storage()?;
    let points = checked
        .await_points(identity)
        .ok_or("future Drop lost its checked suspension points")?;
    let pinned = checked
        .pinned_await_roots(identity)
        .ok_or("future Drop lost its actual checked pinned roots")?;
    coroutines::drop_entry(facts, future, (points, &template.body, pinned)).map_err(String::from)
}
