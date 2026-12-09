//! Actual physical frame coordinates supply data, never a generated-family permit.
use crate::{
    body::ir::{
        Body, LocalId, LocalKind, Owner, Place, Projection, ProjectionId, ProjectionKind, Rvalue,
    },
    sema::model::Declarations,
    types::{Kind, ListId, Primitive, Store, TypeId, arguments::Argument, substitute::Bound},
};

pub(super) const fn relocate_place(place: Place, projections: u32) -> Place {
    match place {
        Place::Local(local) => Place::Local(LocalId(local.0 + 2)),
        Place::Projection(id) => Place::Projection(ProjectionId(id.0 + projections)),
        Place::Static(_) | Place::Temporary(_) => place,
    }
}

pub(super) fn relocate_value(value: &mut Rvalue, projections: u32) {
    let (Rvalue::Address(place)
    | Rvalue::Borrow { place, .. }
    | Rvalue::Read(place)
    | Rvalue::Length(place)
    | Rvalue::TextEquals { place, .. }
    | Rvalue::IsVariant { place, .. }
    | Rvalue::Reborrow { place, .. }
    | Rvalue::Validate(place)) = value
    else {
        return;
    };
    *place = relocate_place(*place, projections);
}

pub(super) fn native_scalar(types: &Store, ty: TypeId) -> bool {
    matches!(types.kind(ty), Some(Kind::Primitive(primitive)) if primitive.integer().is_some()
        || matches!(primitive, Primitive::Bool | Primitive::Char | Primitive::F32 | Primitive::F64))
}

pub(super) fn capture_types(types: &Store, future: TypeId) -> Result<&[TypeId], &'static str> {
    let captures = capture_list(types, future)?;
    types.list(captures).ok_or("future lost its checked inputs")
}

pub(super) fn capture_list(types: &Store, future: TypeId) -> Result<ListId, &'static str> {
    let Some(Kind::Future {
        identity,
        arguments,
    }) = types.kind(future)
    else {
        return Err("future requires its actual complete capture family");
    };
    let application = types.future_application(identity, arguments)?;
    let captures = types
        .list(application.captures)
        .ok_or("future lost its checked inputs")?;
    let storage = types.future_storage(identity, arguments)?;
    let Some((state, fields)) = types.list(storage).and_then(<[_]>::split_first) else {
        return Err("future lost its actual state and capture storage");
    };
    if !matches!(
        types.kind(*state),
        Some(Kind::Primitive(
            Primitive::U8 | Primitive::U16 | Primitive::U32
        ))
    ) || !fields.starts_with(captures)
    {
        return Err("future frame differs from its actual state and capture storage");
    }
    // Aggregate capture slots require the checked cleanup proof used for a
    // suspended frame or for a frame containing just its authored captures.
    if !types.has_suspension_frame(future)
        && !types.has_checked_capture_frame(future)
        && captures.iter().any(|&ty| !native_scalar(types, ty))
    {
        return Err("straight-line future frame requires cleanup-free scalar captures");
    }
    Ok(application.captures)
}

/// Imported caller lifetimes are independently rigid in the generated body.
/// `first` reserves the body's own prefix (the receiver lifetime for Drop).
pub(super) fn open_execution_frame(
    facts: &mut Declarations,
    selected: TypeId,
    first: u32,
) -> Result<(TypeId, u32), &'static str> {
    if facts.types.has_scoped_regions(selected, 0) == Some(false) {
        facts.prepare_future_frame_fields(selected)?;
        return Ok((selected, first));
    }
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    let mut opened = Bound::universals_charged(first, &pay)?;
    let Argument::Type(frame) =
        opened.apply_argument_charged(types, Argument::Type(selected), &pay)?
    else {
        return Err("generated future changed its actual execution frame type");
    };
    let universals = u32::try_from(opened.universal_count())
        .ok()
        .and_then(|count| first.checked_add(count))
        .ok_or("too many future execution lifetimes")?;
    facts.prepare_future_frame_fields(frame)?;
    Ok((frame, universals))
}

pub(crate) fn field(
    types: &Store,
    body: &Body,
    projection: &Projection,
) -> Result<u32, &'static str> {
    let Owner::FutureEntry { key, .. } = body.owner else {
        return Err("future field requires its actual generated family owner");
    };
    let ProjectionKind::FutureField(index) = projection.kind else {
        return Err("future field query requires its typed coordinate");
    };
    let Some(Kind::Future { identity, .. }) = types.kind(key.future) else {
        return Err("future field owner lost its genuine complete application");
    };
    let frame = body
        .place_type(projection.base)
        .ok_or("future field lost its actual execution frame")?;
    let Some(Kind::Future {
        identity: selected,
        arguments,
    }) = types.kind(frame)
    else {
        return Err("future field base is not its actual execution frame");
    };
    // Each entry opens the selected family in its own signature. Its permit
    // separately authenticates the resulting exact frame type.
    let root = match key.operation {
        crate::types::future::Operation::Drop => ProjectionId(0),
        crate::types::future::Operation::Poll => ProjectionId(1),
    };
    if identity != selected
        || (frame != key.future && projection.base != Place::Projection(root))
        || types.contains_parameters(frame) != Some(false)
        || types.contains_projections(frame) != Some(false)
    {
        return Err("future field changed its complete closed frame identity");
    }
    let storage = types.future_storage(identity, arguments)?;
    if types
        .list(storage)
        .and_then(|fields| fields.get(index as usize))
        .copied()
        != Some(projection.ty)
    {
        return Err("future field differs from its actual storage index/type");
    }
    Ok(index)
}

pub(crate) fn transfer(
    types: &Store,
    body: &Body,
    source: ProjectionId,
    target: LocalId,
) -> Result<Projection, &'static str> {
    let projection = *body
        .projections
        .get(source.0 as usize)
        .ok_or("future transfer lost its actual source projection")?;
    if field(types, body, &projection)? == 0 {
        return Err("future transfer cannot consume the state discriminant");
    }
    let local = body
        .locals
        .get(target.0 as usize)
        .ok_or("future transfer lost its actual owned target")?;
    if local.kind != LocalKind::Binding || local.ty != projection.ty {
        return Err("future transfer changes its actual owned target kind/type");
    }
    Ok(projection)
}

/// A generated drop may use a nonempty frame coordinate or one of its fixed
/// fields. Crossing any reference or indexing expression would drop other storage.
pub(crate) fn cleanup_projection(
    types: &Store,
    body: &Body,
    mut id: ProjectionId,
) -> Result<(), &'static str> {
    loop {
        let projection = body
            .projections
            .get(id.0 as usize)
            .ok_or("future cleanup lost its actual projection")?;
        match projection.kind {
            ProjectionKind::FutureField(_) if field(types, body, projection)? != 0 => return Ok(()),
            ProjectionKind::Field(_) => {
                let Place::Projection(parent) = projection.base else {
                    return Err("future cleanup field does not belong to its frame");
                };
                if parent.0 >= id.0 {
                    return Err("future cleanup field has no fixed parent coordinate");
                }
                id = parent;
            }
            _ => return Err("future cleanup cannot destroy this frame coordinate"),
        }
    }
}

/// Identify an ordinary owned product coordinate, never a raw or borrowed
/// address. The suspension permit authenticates which such fields are vacant.
pub(crate) fn hole(body: &Body, id: ProjectionId, target: LocalId) -> Result<(), &'static str> {
    if !matches!(body.owner, Owner::FutureEntry { .. })
        || body.locals.get(target.0 as usize).map(|local| local.kind) != Some(LocalKind::Binding)
    {
        return Err("future vacancy requires its generated owner and actual binding");
    }
    let mut next = id;
    loop {
        let projection = body
            .projections
            .get(next.0 as usize)
            .ok_or("future vacancy lost its actual product coordinate")?;
        if !matches!(
            projection.kind,
            ProjectionKind::Field(_) | ProjectionKind::ConstantIndex(_)
        ) {
            return Err("future vacancy requires a fixed owned product coordinate");
        }
        match projection.base {
            Place::Local(local) if local == target => return Ok(()),
            Place::Projection(base) if base.0 < next.0 => next = base,
            _ => return Err("future vacancy changed its physical root"),
        }
    }
}

/// A saved cleanup flag occupies a non-discriminant boolean of the exact frame.
pub(crate) fn flag_slot(types: &Store, body: &Body, id: ProjectionId) -> Result<(), &'static str> {
    let projection = body
        .projections
        .get(id.0 as usize)
        .ok_or("future flag lost its actual frame coordinate")?;
    if field(types, body, projection)? == 0
        || projection.ty != TypeId::primitive(crate::types::Primitive::Bool)
    {
        return Err("future flag requires a dedicated non-state boolean field");
    }
    Ok(())
}
