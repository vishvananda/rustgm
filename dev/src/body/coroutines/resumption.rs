//! A scalar future moves its checked body into the required poll entry.
use super::{Constructed, Permit, permit::Identity, poll_segment::Segment};
use crate::{
    body::{
        instantiate::Materialized,
        ir::{
            Action, BinaryOperands, Block, BlockId, Body, Local, LocalId, LocalKind, Owner, Place,
            Projection, ProjectionId, ProjectionKind, Rvalue, Statement, Terminator, Value,
            ValueId, ValueList,
        },
        scopes, storage,
    },
    lex::token::Punctuation,
    sema::{
        compiler_items::FutureGuards,
        coroutine_methods::Entry,
        members::Selection,
        model::{Declarations, Scalar},
    },
    types::{Kind, Primitive, Store, TypeId, callable::Convention},
};

pub(crate) fn build(
    facts: &mut Declarations,
    application: Materialized,
    entry: &Entry,
    guards: FutureGuards,
) -> Result<Constructed, &'static str> {
    entry.method.validate(facts)?;
    let (_, source) = facts.checked_future_origin(entry.method.key().future)?;
    let (mut body, mut contract) = application.into_empty_async_parts()?;
    let output = scalar_output(&facts.types, entry.method.key().future)?;
    let segment = require_source(&body)?;
    let captures = super::framing::capture_types(&facts.types, entry.method.key().future)?;
    if captures.len() != segment.captures as usize
        || body
            .locals
            .iter()
            .zip(captures)
            .any(|(local, ty)| local.ty != *ty)
    {
        return Err("poll capture frame differs from its actual checked parameters");
    }
    if body.result != output {
        return Err("poll body output differs from its actual future application");
    }
    if body.promotions.is_some() {
        return Err("selected scalar poll must finish its actual promotion materialization");
    }
    if !matches!(body.owner, Owner::AsyncApplication { future, .. } if future==entry.method.key().future)
        || body.source != source
        || contract.key != body.key()
        || contract.source != body.source
        || contract.universals != 0
        || !contract.parameters.is_empty()
        || !contract.assumptions.is_empty()
        || !contract.type_assumptions.is_empty()
        || contract.output.is_some()
    {
        return Err("scalar poll requires its actual closed checked application contract");
    }
    prepay(facts, &body, segment)?;
    body.owner = Owner::FutureEntry {
        key: entry.method.key(),
        signature: entry.public,
        execution: entry.execution,
    };
    body.instance = Some(entry.method.instance());
    body.result = entry.result;
    frame(&facts.types, &mut body, entry, segment.captures)?;
    // The execution frame has new nominal applications after ordinary materialization.
    // Reuse canonical field substitution before any immutable ownership/layout view.
    for local in &body.locals {
        facts.aggregates.prepare(&mut facts.types, local.ty)?;
    }
    facts.aggregates.prepare(&mut facts.types, body.result)?;
    cleanup_free_protocol(facts, &body, output)?;
    values(&mut body, entry, segment);
    flow(facts, &mut body, segment, guards)?;
    // The retained source expressions keep their specialized obligations and proofs.
    contract.key = body.key();
    contract.signature = Some(entry.execution);
    contract.universals = 3;
    let permit = Permit {
        identity: Identity::Poll {
            instance: entry.method.instance(),
            pin_field: entry.pin_field,
            ready: entry.ready,
            guards,
        },
        future: entry.method.key().future,
        public: entry.public,
        execution: entry.execution,
        source,
        arena: facts.types.future_proof_arena(entry.method.key().future)?,
    };
    permit.require_current(&facts.types, &body)?;
    Ok(Constructed {
        body,
        contract,
        permit,
    })
}

pub(crate) fn uses_scalar_poll(types: &Store, body: &Body) -> bool {
    super::framing::native_scalar(types, body.result)
        && body.blocks.len() == 1
        && body.arguments.is_empty()
        && body.projections.is_empty()
        && body.static_types.is_none()
        && body
            .locals
            .iter()
            .all(|local| matches!(local.kind, LocalKind::Parameter(_)))
}

fn require_source(body: &Body) -> Result<Segment, &'static str> {
    if body.instance.is_some()
        || body.const_context
        || !body.projections.is_empty()
        || !body.arguments.is_empty()
        || !body.temporaries.is_empty()
        || body.owned.is_some()
        || !body.guards.is_empty()
        || !body.guard_places.is_empty()
        || body.assembly.is_some()
        || body.static_types.is_some()
        || body
            .promotions
            .as_ref()
            .is_some_and(|promotions| !promotions.is_empty())
        || body.closure_calls.is_some()
        || body.has_resolved_callables()
    {
        return Err(
            "future poll requires the actual scalar body profile; wider CFG remains required",
        );
    }
    let segment = Segment::from_source(body)?;
    lexical_endpoints(
        body,
        storage::Location::At {
            block: BlockId(0),
            before: segment.source_exit(),
        },
    )?;
    Ok(segment)
}

pub(super) fn frame(
    types: &Store,
    body: &mut Body,
    entry: &Entry,
    captures: u32,
) -> Result<(), &'static str> {
    let Some(Kind::Function {
        parameters,
        result,
        unsafe_: false,
        convention: Convention::RUST,
        bound_regions,
    }) = types.kind(entry.execution)
    else {
        return Err("poll lost its actual three-slot execution signature");
    };
    let [pin, context] = types.list(parameters).ok_or("poll lost its input list")? else {
        return Err("poll requires actual Pin and Context parameters");
    };
    let Some(Kind::Adt(_, arguments)) = types.kind(*pin) else {
        return Err("poll receiver lost actual Pin identity");
    };
    let mut arguments = types
        .arguments(arguments)
        .ok_or("poll receiver arguments are invalid")?;
    let Some(crate::types::arguments::Argument::Type(pointer)) = arguments.next() else {
        return Err("poll receiver requires its actual one pointer argument");
    };
    if arguments.next().is_some() {
        return Err("poll receiver has unexpected extra pointer arguments");
    }
    let Some(Kind::Reference {
        region,
        mutable: true,
        referent,
    }) = types.kind(pointer)
    else {
        return Err("poll frame lost its actual mutable Pin pointer");
    };
    if bound_regions != entry.universals || referent != entry.frame || result != entry.result {
        return Err("poll frame differs from its exact future/result application");
    }
    for (index, local) in (0..).zip(&mut body.locals) {
        if index < captures {
            local.kind = LocalKind::Binding;
            local.storage_parent = Some(LocalId(index + 1));
        } else {
            local.storage_parent = Some(
                local
                    .storage_parent
                    .map_or(Segment::CONTEXT, |parent| Segment::capture_local(parent.0)),
            );
        }
    }
    let projection_offset = captures + 3;
    relocate_source(body, projection_offset);
    for (ordinal, ty) in [*pin, *context].into_iter().enumerate() {
        body.locals.push(Local {
            scope: scopes::Id(0),
            storage_parent: if ordinal == 0 {
                None
            } else {
                Some(Segment::PIN)
            },
            ty,
            kind: LocalKind::Parameter(
                u32::try_from(ordinal).map_err(|_| "invalid poll parameter")?,
            ),
            definition: None,
            mutable: false,
            source: body.root_site(),
        });
    }
    body.locals.rotate_right(2);
    body.projections.extend([
        Projection {
            base: Place::Local(Segment::PIN),
            kind: ProjectionKind::Field(Selection::Nominal(entry.pin_field)),
            ty: pointer,
        },
        Projection {
            base: Place::Projection(ProjectionId(0)),
            kind: ProjectionKind::Dereference {
                region,
                mutable: true,
            },
            ty: referent,
        },
        Projection {
            base: Place::Projection(ProjectionId(1)),
            kind: ProjectionKind::FutureField(0),
            ty: types.future_state_type(referent)?,
        },
    ]);
    for (index, local) in (1..=captures).zip(&body.locals[2..]) {
        body.projections.push(Projection {
            base: Place::Projection(ProjectionId(1)),
            kind: ProjectionKind::FutureField(index),
            ty: local.ty,
        });
    }
    body.projections.rotate_right(projection_offset as usize);
    Ok(())
}

fn relocate_source(body: &mut Body, projection_offset: u32) {
    for value in &mut body.values {
        super::framing::relocate_value(&mut value.kind, projection_offset);
    }
    for projection in &mut body.projections {
        projection.base = super::framing::relocate_place(projection.base, projection_offset);
    }
    for guard in &mut body.guards {
        guard.views_start += 2;
        guard.views_end += 2;
    }
    for place in &mut body.guard_places {
        *place = super::framing::relocate_place(*place, projection_offset);
    }
}

fn values(body: &mut Body, entry: &Entry, segment: Segment) {
    body.scalars
        .extend([Scalar::Integer(0), Scalar::Integer(1), Scalar::Integer(2)]);
    body.arguments.push(segment.result);
    body.values.extend([
        Value {
            ty: byte(),
            kind: Rvalue::Read(Place::Projection(ProjectionId(2))),
        },
        Value {
            ty: byte(),
            kind: Rvalue::Scalar(segment.scalar(0)),
        },
        Value {
            ty: TypeId::primitive(Primitive::Bool),
            kind: Rvalue::Binary {
                operands: BinaryOperands::Neither,
                operator: Punctuation::EqualEqual,
                left: segment.value(0),
                right: segment.value(1),
            },
        },
        Value {
            ty: byte(),
            kind: Rvalue::Scalar(segment.scalar(1)),
        },
        Value {
            ty: byte(),
            kind: Rvalue::Scalar(segment.scalar(2)),
        },
        Value {
            ty: entry.result,
            kind: Rvalue::Aggregate {
                variant: Some(entry.ready),
                fields: ValueList { start: 0, end: 1 },
            },
        },
    ]);
}

fn flow(
    facts: &Declarations,
    body: &mut Body,
    segment: Segment,
    guards: FutureGuards,
) -> Result<(), &'static str> {
    let original_block = body
        .blocks
        .pop()
        .ok_or("poll lost its actual source block")?;
    let source = body.root_site();
    let prelude = [
        Action::StorageLive(Segment::PIN),
        Action::StorageLive(Segment::CONTEXT),
        Action::Project(ProjectionId(0)),
        Action::Project(ProjectionId(1)),
        Action::Project(ProjectionId(2)),
        Action::Evaluate(segment.value(0)),
        Action::Evaluate(segment.value(1)),
        Action::Evaluate(segment.value(2)),
        Action::Evaluate(segment.value(3)),
        Action::Evaluate(segment.value(4)),
        Action::Store {
            place: Place::Projection(ProjectionId(2)),
            value: segment.value(3),
        },
    ];
    drop(
        body.statements
            .splice(..0, prelude.map(|action| Statement { source, action })),
    );
    let captured_end = if segment.captures == 0 {
        None
    } else {
        let mut end = body
            .statements
            .pop()
            .ok_or("poll lost its authored storage end")?;
        end.action = Action::end_storage(
            Segment::capture_local(0),
            Segment::capture_local(segment.captures - 1),
        );
        Some(end)
    };
    let transfer_at = segment.transfers_at() as usize;
    for (index, statement) in
        (0..segment.captures).zip(&mut body.statements[Segment::START as usize..transfer_at])
    {
        statement.action = Action::StorageLive(Segment::capture_local(index));
    }
    let transfers = (0..segment.captures).flat_map(|index| {
        let projection = ProjectionId(index + 3);
        [
            Action::Project(projection),
            Action::FutureTake {
                projection,
                target: Segment::capture_local(index),
            },
        ]
        .map(|action| Statement { source, action })
    });
    drop(body.statements.splice(transfer_at..transfer_at, transfers));
    body.blocks.push(Block {
        start: 0,
        end: Segment::START - 1,
        source,
        terminator: Terminator::Branch {
            condition: segment.value(2),
            yes: BlockId(1),
            no: BlockId(2),
        },
    });
    statement(body, Action::Evaluate(segment.value(5)));
    statement(
        body,
        Action::Store {
            place: Place::Projection(ProjectionId(2)),
            value: segment.value(4),
        },
    );
    remap_endpoints(body, segment)?;
    body.statements.extend(captured_end);
    statement(body, Action::StorageDead(Segment::CONTEXT));
    statement(body, Action::StorageDead(Segment::PIN));
    let end = segment.end();
    body.blocks.push(Block {
        start: Segment::START - 1,
        end,
        source: original_block.source,
        terminator: Terminator::Return(segment.value(5)),
    });
    super::invalid_poll::append(facts, body, segment.value(0), segment.value(4), guards)
}

fn remap_endpoints(body: &mut Body, segment: Segment) -> Result<(), &'static str> {
    let storage = body
        .storage
        .as_mut()
        .ok_or("poll lost its actual source storage")?;
    for exit in &mut storage.exits {
        let storage::Location::At {
            block: BlockId(0),
            before,
        } = exit.location
        else {
            return Err("scalar poll lost its actual source-block exit");
        };
        if before != segment.source_exit() {
            return Err("poll source exit differs from its checked completion offset");
        }
        exit.location = storage::Location::At {
            block: BlockId(1),
            before: segment.ready_at() + 2,
        };
    }
    Ok(())
}

fn statement(body: &mut Body, action: Action) {
    body.statements.push(Statement {
        source: body.root_site(),
        action,
    });
}
fn byte() -> TypeId {
    TypeId::primitive(Primitive::U8)
}

fn prepay(facts: &Declarations, body: &Body, segment: Segment) -> Result<(), &'static str> {
    use crate::support::retained::Growth;
    let mut growth = Growth::default();
    growth.include(Growth::vector::<Local>(
        body.locals.len(),
        body.locals.capacity(),
        2,
    ));
    growth.include(Growth::vector::<Projection>(
        body.projections.len(),
        body.projections.capacity(),
        3 + segment.captures as usize,
    ));
    growth.include(Growth::vector::<Value>(
        body.values.len(),
        body.values.capacity(),
        Segment::ADDED_VALUES,
    ));
    growth.include(Growth::vector::<Statement>(
        body.statements.len(),
        body.statements.capacity(),
        Segment::ADDED_STATEMENTS + 2 * segment.captures as usize,
    ));
    growth.include(Growth::vector::<Block>(
        body.blocks.len(),
        body.blocks.capacity(),
        2,
    ));
    growth.include(Growth::vector::<Scalar>(
        body.scalars.len(),
        body.scalars.capacity(),
        Segment::ADDED_SCALARS,
    ));
    growth.include(Growth::vector::<ValueId>(
        body.arguments.len(),
        body.arguments.capacity(),
        1,
    ));
    facts.charge_caller_inputs(
        512usize
            .saturating_add(growth.work)
            .saturating_add(body.values.len().saturating_mul(3)),
        size_of::<Constructed>().saturating_add(growth.bytes),
    )
}

pub(super) fn require_original(
    original: &Body,
    body: &Body,
    guards: FutureGuards,
) -> Result<(), &'static str> {
    let source = require_source(original)?;
    let retained = Segment::from_poll(body, original.result, guards.added_values())?;
    if body.source != original.source
        || source != retained
        || !source.matches(original, body)?
        || body.blocks.get(1).map(|block| block.source)
            != original.blocks.first().map(|block| block.source)
    {
        return Err("generated poll changed its actual checked source scalar segment");
    }
    let before = original
        .storage
        .as_ref()
        .ok_or("checked scalar source lost its actual lexical scope")?;
    let after = body
        .storage
        .as_ref()
        .ok_or("generated scalar poll lost its actual lexical scope")?;
    if before.scope_work != after.scope_work
        || before.scopes.len() != after.scopes.len()
        || before.exits.len() != after.exits.len()
        || before
            .scopes
            .iter()
            .zip(&after.scopes)
            .any(|(before, after)| {
                before.parent != after.parent
                    || before.source != after.source
                    || before.kind != after.kind
            })
        || before
            .exits
            .iter()
            .zip(&after.exits)
            .any(|(before, after)| before.end != after.end)
    {
        return Err("generated poll changed its checked source lexical identity");
    }
    Ok(())
}

pub(super) fn validate(types: &Store, body: &Body, permit: &Permit) -> Result<(), &'static str> {
    let Identity::Poll {
        instance,
        pin_field,
        ready,
        guards,
    } = permit.identity
    else {
        return Err("poll validation requires its actual private operation");
    };
    let Some(Kind::FunctionItem { signature, .. }) = types.kind(instance.ty()) else {
        return Err("poll permit lost its actual required function item");
    };
    let Some(Kind::Function {
        parameters,
        result,
        unsafe_: false,
        convention: Convention::RUST,
        bound_regions: 3,
    }) = types.kind(permit.execution)
    else {
        return Err("poll permit lost its actual execution signature");
    };
    let output = scalar_output(types, permit.future)?;
    let segment = Segment::from_poll(body, output, guards.added_values())?;
    if signature != permit.public
        || types.contains_parameters(instance.ty()) != Some(false)
        || types.contains_projections(instance.ty()) != Some(false)
        || body.source != permit.source
        || body.instance != Some(instance)
        || body.result != result
        || body.const_context
        || !matches!(body.owner,Owner::FutureEntry {key,signature,execution} if Some(key)==permit.entry() && signature==permit.public && execution==permit.execution)
        || body.projections.len() != segment.captures as usize + 3
        || !body.temporaries.is_empty()
        || body.owned.is_some()
        || !body.guards.is_empty()
        || !body.guard_places.is_empty()
        || body.assembly.is_some()
        || body.scalars[segment.scalars as usize..]
            != [Scalar::Integer(0), Scalar::Integer(1), Scalar::Integer(2)]
    {
        return Err("poll changed its actual family, signature or scalar frame");
    }
    frame_contract(types, body, permit, parameters, pin_field, segment)?;
    graph(body, ready, segment)?;
    super::invalid_poll::validate(types, body, 2, segment.value(0), segment.value(4), guards)?;
    lexical_endpoints(
        body,
        storage::Location::At {
            block: BlockId(1),
            before: segment.ready_at() + 2,
        },
    )
}

fn lexical_endpoints(body: &Body, location: storage::Location) -> Result<(), &'static str> {
    let storage = body
        .storage
        .as_ref()
        .ok_or("scalar poll lost its actual source scope chain")?;
    if !matches!(storage.scopes.as_slice(),[root,block,tail] if root.parent.is_none()
        && root.kind==scopes::Kind::Body && block.parent==Some(scopes::Id(0))
        && block.kind==scopes::Kind::Block && tail.parent==Some(scopes::Id(1))
        && tail.kind==scopes::Kind::Tail)
        || storage.exits.len() != 3
    {
        return Err("scalar poll requires its actual Body/Block/Tail scope chain");
    }
    for (exit, (inner, outer)) in storage.exits.iter().zip([
        (scopes::Id(2), Some(scopes::Id(1))),
        (scopes::Id(1), Some(scopes::Id(0))),
        (scopes::Id(0), None),
    ]) {
        if exit.location != location
            || exit.end != storage::End::Scopes(storage::Range { inner, outer })
        {
            return Err("scalar poll changed an actual ordered lexical endpoint");
        }
    }
    Ok(())
}

fn frame_contract(
    types: &Store,
    body: &Body,
    permit: &Permit,
    parameters: crate::types::ListId,
    pin_field: crate::sema::members::FieldId,
    segment: Segment,
) -> Result<(), &'static str> {
    let [pin, context] = types
        .list(parameters)
        .ok_or("poll parameter list is invalid")?
    else {
        return Err("poll lost its actual two parameters");
    };
    for (ordinal, (local, ty)) in body.locals[..2].iter().zip([*pin, *context]).enumerate() {
        if local.ty != ty
            || local.scope != scopes::Id(0)
            || local.definition.is_some()
            || local.mutable
            || local.source != body.root_site()
            || local.kind
                != LocalKind::Parameter(
                    u32::try_from(ordinal).map_err(|_| "invalid poll parameter")?,
                )
            || local.storage_parent
                != if ordinal == 0 {
                    None
                } else {
                    Some(Segment::PIN)
                }
        {
            return Err("poll changed its actual public parameter storage");
        }
    }
    let [pointer, frame, state, ..] = body.projections.as_slice() else {
        return Err("poll lost its actual Pin/frame/state coordinates");
    };
    let Some(Kind::Reference {
        region,
        mutable: true,
        referent,
    }) = types.kind(pointer.ty)
    else {
        return Err("poll lost its actual Pin pointer type");
    };
    if pointer.base != Place::Local(Segment::PIN)
        || !matches!(pointer.kind,ProjectionKind::Field(Selection::Nominal(actual)) if actual==pin_field)
        || frame.base != Place::Projection(ProjectionId(0))
        || frame.ty != permit.future
        || referent != permit.future
        || !matches!(frame.kind,ProjectionKind::Dereference{region:actual,mutable:true} if actual==region)
        || state.base != Place::Projection(ProjectionId(1))
        || state.ty != byte()
        || !matches!(state.kind, ProjectionKind::FutureField(0))
    {
        return Err("poll changed its exact authenticated frame/state place");
    }
    segment.validate_captures(body, super::framing::capture_types(types, permit.future)?)
}

fn scalar_output(types: &Store, future: TypeId) -> Result<TypeId, &'static str> {
    let Some(Kind::Future {
        identity,
        arguments,
    }) = types.kind(future)
    else {
        return Err("scalar poll requires its actual full future application");
    };
    let family = types.future_application(identity, arguments)?;
    if super::framing::native_scalar(types, family.output) {
        Ok(family.output)
    } else {
        Err("scalar poll requires a native scalar output")
    }
}

/// Pin owns a reference, Context remains borrowed and the actual Poll owns the payload.
pub(super) fn cleanup_free_protocol(
    facts: &Declarations,
    body: &Body,
    output: TypeId,
) -> Result<(), &'static str> {
    let catalog = facts
        .source_bindings
        .as_deref()
        .ok_or("poll cleanup requires its actual source inventory")?;
    catalog.require_source_destructors_prepared()?;
    catalog.require_async_destructor_registration()?;
    let Some(Kind::Adt(pin, _)) = body
        .locals
        .get(Segment::PIN.0 as usize)
        .and_then(|local| facts.types.kind(local.ty))
    else {
        return Err("poll cleanup lost its actual owned Pin input");
    };
    let Some(Kind::Adt(poll, arguments)) = facts.types.kind(body.result) else {
        return Err("poll cleanup lost its actual Ready result");
    };
    let mut arguments = facts
        .types
        .arguments(arguments)
        .ok_or("poll cleanup result arguments are invalid")?;
    if arguments.next() != Some(crate::types::arguments::Argument::Type(output))
        || arguments.next().is_some()
    {
        return Err("generated poll requires its actual output cleanup contract");
    }
    facts.charge_caller_inputs(2, 0)?;
    for item in [pin, poll] {
        if facts.destructors.item(item).is_some() || facts.destructors.async_item(item).is_some() {
            return Err("poll requires actual owned Pin/Poll cleanup before completion");
        }
    }
    Ok(())
}

fn generated_values(
    body: &Body,
    ready: crate::sema::members::VariantId,
    segment: Segment,
) -> Result<(), &'static str> {
    let values = body
        .values
        .iter()
        .skip(segment.values as usize)
        .take(Segment::ADDED_VALUES);
    for (index, value) in (0_u32..).zip(values) {
        let valid = match index {
            0 => {
                value.ty == byte()
                    && matches!(value.kind, Rvalue::Read(Place::Projection(ProjectionId(2))))
            }
            1 | 3 | 4 => {
                let slot = if index == 1 { 0 } else { index - 2 };
                value.ty == byte()
                    && matches!(value.kind, Rvalue::Scalar(id) if id == segment.scalar(slot))
            }
            2 => {
                value.ty == TypeId::primitive(Primitive::Bool)
                    && matches!(
                        value.kind,
                        Rvalue::Binary {
                            operands: BinaryOperands::Neither,
                            operator: Punctuation::EqualEqual,
                            left, right,
                        } if left == segment.value(0) && right == segment.value(1)
                    )
            }
            5 => {
                value.ty == body.result
                    && matches!(value.kind,Rvalue::Aggregate{variant:Some(actual),fields:ValueList{start:0,end:1}} if actual==ready)
            }
            _ => false,
        };
        if !valid {
            return Err("poll changed its actual scalar/state/Ready values");
        }
    }
    Ok(())
}

fn graph(
    body: &Body,
    ready: crate::sema::members::VariantId,
    segment: Segment,
) -> Result<(), &'static str> {
    if body.statements.len() < segment.end() as usize || body.blocks.len() < 3 {
        return Err("poll changed its actual state graph dimensions");
    }
    generated_values(body, ready, segment)?;
    let ready_at = segment.ready_at();
    let captured_end = (segment.captures != 0).then_some(ready_at + 2);
    let context_end = segment.end() - 2;
    for (index, statement) in (0_u32..).zip(body.statements.iter().take(segment.end() as usize)) {
        if (Segment::START..ready_at).contains(&index) {
            continue;
        }
        let valid = match index {
            0 | 1 => {
                matches!(statement.action, Action::StorageLive(id) if id == LocalId(index))
            }
            2..=4 => {
                matches!(statement.action, Action::Project(id) if id == ProjectionId(index - 2))
            }
            5..=9 => {
                matches!(statement.action, Action::Evaluate(id) if id == segment.value(index - 5))
            }
            index if index == 10 || index == ready_at + 1 => {
                matches!(statement.action, Action::Store { place: Place::Projection(ProjectionId(2)), value }
                    if value == segment.value(if index == 10 { 3 } else { 4 }))
            }
            index if index == ready_at => {
                matches!(statement.action, Action::Evaluate(id) if id == segment.value(5))
            }
            index if Some(index) == captured_end => segment.ends_captures(statement.action, 2),
            index if index >= context_end => {
                let local = if index == context_end {
                    Segment::CONTEXT
                } else {
                    Segment::PIN
                };
                matches!(statement.action, Action::StorageDead(id) if id == local)
            }
            _ => false,
        };
        if !valid || (Some(index) != captured_end && statement.source != body.root_site()) {
            return Err("poll changed its poison/source/completion ordering");
        }
    }
    let end = segment.end();
    for (index, block) in body.blocks.iter().take(2).enumerate() {
        let (start, end) = [(0, Segment::START - 1), (Segment::START - 1, end)][index];
        let valid = match index {
            0 => matches!(
                block.terminator,
                Terminator::Branch {
                    condition,
                    yes: BlockId(1),
                    no: BlockId(2)
                } if condition == segment.value(2)
            ),
            1 => matches!(block.terminator, Terminator::Return(id) if id == segment.value(5)),
            _ => false,
        };
        if !valid
            || block.start != start
            || block.end != end
            || (index != 1 && block.source != body.root_site())
        {
            return Err("poll changed its entry/completion state dispatch");
        }
    }
    Ok(())
}
