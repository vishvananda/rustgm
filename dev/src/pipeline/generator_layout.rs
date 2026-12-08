//! Close the physical frame of a checked generator with cleanup-free storage.
use crate::{
    body::{
        generators::{FixedRoot, coordinates::Inventory},
        ir::{BodyKey, LocalId, LocalKind, Owner, Place},
    },
    borrow::{liveness::suspension::YieldPoint, templates::Checked},
    resolve::{body_origin::BodyOrigin, expansion::Report, model::DefId, unit::NodeKey},
    sema::{model::Declarations, nested_outputs::ResumableBody},
    support::hash::HashSet,
    types::{GenericArgs, Kind, Primitive, TypeId},
};

#[derive(Clone, Copy)]
enum FrameStep {
    Visit(DefId, BodyOrigin),
    Seal(DefId, BodyOrigin),
}

pub(crate) fn prepare(
    report: &Report,
    facts: &mut Declarations,
    checked: &Checked<'_>,
) -> Result<(), &'static str> {
    let mut bodies = facts
        .generator_blocks()
        .map(|(_, block)| &block.body)
        .chain(facts.imported_resumables())
        .map(|body| (body.owner, body.origin))
        .collect::<Vec<_>>();
    // Ordinary source-free consumers have no generated-body ledger to pay.
    if bodies.is_empty() {
        return Ok(());
    }
    bodies.sort_unstable_by_key(|(owner, _)| owner.0);
    facts.charge_caller_inputs(
        bodies.len(),
        bodies.len().saturating_mul(size_of::<FrameStep>()),
    )?;
    let mut work = bodies
        .into_iter()
        .rev()
        .map(|(owner, origin)| FrameStep::Visit(owner, origin))
        .collect::<Vec<_>>();
    let mut active = HashSet::default();
    let mut sealed = HashSet::default();
    while let Some(step) = work.pop() {
        match step {
            FrameStep::Visit(owner, _) if sealed.contains(&owner) => {}
            FrameStep::Visit(owner, origin) => {
                if !active.insert(owner) {
                    return Err("recursive by-value generator destruction dependency");
                }
                facts.charge_caller_inputs(1, 2 * size_of::<FrameStep>())?;
                work.push(FrameStep::Seal(owner, origin));
                schedule_children(facts, checked, owner, &mut work)?;
            }
            FrameStep::Seal(owner, origin) => {
                seal(report, facts, checked, owner, origin)?;
                active.remove(&owner);
                sealed.insert(owner);
            }
        }
    }
    // Sealing a generator can unblock returned opaque wrappers even when
    // the frame itself has no generic arguments. Drain the incremental
    // opaque readiness queue after every nonempty generator batch.
    facts.prepare_opaque_storage()?;
    Ok(())
}

fn schedule_children(
    facts: &Declarations,
    checked: &Checked<'_>,
    owner: DefId,
    work: &mut Vec<FrameStep>,
) -> Result<(), &'static str> {
    let (template, _, _) = checked
        .generator_body(BodyKey::GeneratorBody(owner))
        .ok_or("generator frame requires its actual checked original")?;
    let body = &template.body;
    let count = body.locals.len() + body.values.len() + body.projections.len();
    facts.charge_caller_inputs(count, 0)?;
    let mut children = HashSet::default();
    for ty in super::frame_cleanup::candidates(template) {
        if let Some(child) = facts.generated_resumable(ty)
            && children.insert(child.owner)
        {
            facts.charge_caller_inputs(1, 2 * size_of::<FrameStep>())?;
            work.push(FrameStep::Visit(child.owner, child.origin));
        }
    }
    Ok(())
}

fn seal(
    report: &Report,
    facts: &mut Declarations,
    checked: &Checked<'_>,
    owner: DefId,
    origin: BodyOrigin,
) -> Result<(), &'static str> {
    let key = BodyKey::GeneratorBody(owner);
    let (template, input, proof) = checked
        .generator_body(key)
        .ok_or("generator frame requires its actual checked original")?;
    let body = &template.body;
    let original = crate::body::generators::original(facts, body)?;
    let Owner::GeneratorBody {
        definition,
        generator,
        signature,
    } = body.owner
    else {
        return Err("generator frame requires its distinct authored body");
    };
    if definition != owner
        || body.source != origin
        || input.key != body.key()
        || proof.key != input.key
        || proof.source != body.source
        || input.source != body.source
        || input.signature != Some(signature)
        || !proof.hidden_regions.is_empty()
    {
        return Err("generator frame changed its checked source or lifetime owner");
    }
    let points = checked.yield_points(&facts.types, key)?;
    let fields = fields(facts, body, original, points)?;
    let owners = checked.generator_suspension_owners(key).unwrap_or(&[]);
    if !super::frame_cleanup::types_cleanup_free(
        facts,
        template,
        proof,
        fields.iter().chain(owners).copied(),
    )? {
        return Err("generator frame requires checked cancellation for live destruction");
    }
    let shape = {
        let (types, payments) = facts.caller_input_store()?;
        let pay = |work, bytes| payments.charge(work, bytes);
        let fields = types.intern_list_observed::<true>(&fields, &pay)?;
        types.intern_observed::<true>(Kind::Tuple(fields), &pay)?
    };
    if let Some(source) = origin.source() {
        publish(report, facts, source, generator, shape)?;
    } else {
        publish_imported(facts, generator, shape)?;
    }
    Ok(())
}

fn fields(
    facts: &Declarations,
    body: &crate::body::ir::Body,
    original: &ResumableBody,
    points: &[YieldPoint],
) -> Result<Vec<TypeId>, &'static str> {
    let final_state = points
        .len()
        .checked_add(2)
        .ok_or("too many generator states")?;
    let state = if u8::try_from(final_state).is_ok() {
        Primitive::U8
    } else if u16::try_from(final_state).is_ok() {
        Primitive::U16
    } else {
        u32::try_from(final_state).map_err(|_| "too many generator states")?;
        Primitive::U32
    };
    let captures = original.captures(&facts.types)?;
    let source = original
        .origin
        .source()
        .and_then(|source| facts.generator_block(source));
    let size = points
        .iter()
        .fold(1_usize.saturating_add(captures.len()), |count, point| {
            count.saturating_add(point.live_after.len())
        });
    facts.charge_caller_inputs(
        size.saturating_add(body.projections.len()),
        size.saturating_mul(size_of::<LocalId>() + size_of::<TypeId>())
            .saturating_add(
                body.projections
                    .len()
                    .saturating_mul(size_of::<Option<LocalId>>()),
            ),
    )?;
    let mut fields = Vec::with_capacity(size);
    fields.push(TypeId::primitive(state));
    let mut recorded = HashSet::default();
    for (index, &ty) in captures.iter().enumerate() {
        let id = u32::try_from(index).map_err(|_| "too many generator inputs")?;
        let local = body
            .locals
            .get(index)
            .ok_or("generator lost its authored capture")?;
        if local.kind != LocalKind::Parameter(id)
            || local.ty != ty
            || source.is_some_and(|block| {
                local.definition != block.inputs.get(index).map(|input| input.binding)
            })
            || facts.types.is_sized(local.ty) != Some(true)
        {
            return Err("generator frame requires its checked sized capture");
        }
        fields.push(local.ty);
        recorded.insert(LocalId(id));
    }
    let indexes = Inventory::collect(body, points)?;
    for &place in points.iter().flat_map(|point| &point.live_after) {
        let Some(FixedRoot::Local(local)) = indexes.root(place) else {
            continue;
        };
        if !recorded.insert(local) {
            continue;
        }
        let ty = body
            .place_type(Place::Local(local))
            .ok_or("generator frame lost its checked saved value")?;
        if ty == TypeId::UNIT {
            continue;
        }
        if facts.types.is_sized(ty) != Some(true) {
            return Err("generator frame requires sized live storage");
        }
        if facts.types.contains_regions(ty) != Some(false) {
            return Err("generator frame requires checked loans for references live across yield");
        }
        fields.push(ty);
    }
    let index = TypeId::primitive(Primitive::Usize);
    fields.extend(std::iter::repeat_n(index, indexes.indexes.len()));
    Ok(fields)
}

fn publish_imported(
    facts: &mut Declarations,
    generator: TypeId,
    shape: TypeId,
) -> Result<(), &'static str> {
    let Some(Kind::Opaque(identity, _)) = facts.types.kind(generator) else {
        return Err("imported generator storage requires its actual opaque result");
    };
    facts.types.publish_storage_head(generator, shape)?;
    facts.wake_opaque_applications(identity)
}

fn publish(
    report: &Report,
    facts: &mut Declarations,
    source: NodeKey,
    generator: TypeId,
    shape: TypeId,
) -> Result<(), &'static str> {
    let Some(Kind::Opaque(identity, arguments)) = facts.types.kind(generator) else {
        return Err("generator storage requires its actual opaque result");
    };
    let declaration = facts
        .opaques
        .declarations
        .get(&identity)
        .ok_or("generator frame lost its actual opaque owner")?;
    declaration.require_current(facts, identity)?;
    let owner = facts
        .generated_resumable(generator)
        .ok_or("generator storage lost its authored body")?
        .owner;
    if declaration.owner != owner
        || declaration.source()? != source
        || declaration.application != generator
        || !declaration.free_regions.is_empty()
        || declaration.inferred.is_some_and(|prior| prior != shape)
        || declaration.hidden.is_some_and(|prior| prior != shape)
    {
        return Err("generator storage changed its actual opaque representation");
    }
    let declaration = facts
        .opaques
        .declarations
        .get_mut(&identity)
        .ok_or("generator frame lost its actual opaque owner")?;
    declaration.inferred = Some(shape);
    facts.close_opaque_results(report, owner, &[])?;
    if arguments == GenericArgs::EMPTY {
        facts.types.publish_storage_head(generator, shape)?;
    }
    Ok(())
}
