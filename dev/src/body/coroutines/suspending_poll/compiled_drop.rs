//! Poll the actual checked child cleanup in its permanent frame coordinate.
use super::{
    BOOL, CONTEXT, Constructed, Emit, FRAME, Identity, LocalId, Owner, Place, ProjectionId,
    ValueId, checked_application, finish_poll, index, prelude, resumption,
};
use crate::{
    body::{
        instantiate::Materialized,
        ir::{
            Action, BlockId, Body, BorrowKind, Local, LocalKind, Projection, ProjectionKind,
            Rvalue, Terminator, VariantId,
        },
        scopes, storage,
    },
    resolve::model::DefId,
    sema::{
        compiler_items::{
            AsyncCleanupMethod, AsyncCleanupOperation, FutureGuards, OpenedAsyncCleanupChild,
            compiler_cleanup_plan, open_async_cleanup_child,
        },
        coroutine_methods::{Entry, FutureMethod},
        members::Selection,
        model::Declarations,
    },
    support::hash::HashMap,
    types::{
        Kind, RegionId, Store, TypeId, arguments::Argument, instance::Instance, substitute::Bound,
    },
};

#[derive(Clone, Copy)]
struct Call {
    item: Instance,
    definition: DefId,
    signature: TypeId,
}

#[derive(Clone, Copy)]
struct Child {
    constructor: Call,
    opened: OpenedAsyncCleanupChild,
    poll: Call,
}

struct Stage {
    child: Child,
    field: ProjectionId,
    result: LocalId,
    path: Box<[ProjectionId]>,
}

#[derive(Clone, Copy)]
struct Graph(u32);

impl Graph {
    fn new(count: usize) -> Result<Self, &'static str> {
        let count = index(count)?;
        if count == 0 || count > (u32::MAX - 5) / 4 {
            return Err("compiler cleanup requires an executable child inventory");
        }
        Ok(Self(count))
    }

    fn init(self, i: u32) -> BlockId {
        BlockId(self.0 + 1 + 3 * i)
    }

    fn poll(self, i: u32) -> BlockId {
        BlockId(self.init(i).0 + 1)
    }

    fn pending(self, i: u32) -> BlockId {
        BlockId(self.init(i).0 + 2)
    }

    fn done(self) -> BlockId {
        self.init(self.0)
    }

    fn invalid(self) -> BlockId {
        BlockId(self.done().0 + 1)
    }

    fn after_resume_test(self, i: u32) -> BlockId {
        if i + 1 < self.0 {
            BlockId(i + 2)
        } else {
            self.invalid()
        }
    }
}

pub(in crate::body::coroutines) struct Evidence {
    frame: TypeId,
    ready: VariantId,
    pending: VariantId,
    stages: Box<[Stage]>,
    slots: Box<[u32]>,
}

pub(crate) fn build(
    facts: &mut Declarations,
    application: Materialized,
    entry: &Entry,
    guards: FutureGuards,
) -> Result<Constructed, &'static str> {
    if facts.panic_strategy != crate::support::runtime_checks::PanicStrategy::Abort {
        return Err("generated recursive cleanup requires its actual unwind continuation");
    }
    let (original, contract, origin, captures) = checked_application(facts, application, entry)?;
    if original.result != TypeId::UNIT || captures != 1 {
        return Err("compiler cleanup requires its actual unit and exclusive capture");
    }
    let mut body = Body::original(
        Owner::FutureEntry {
            key: entry.method.key(),
            signature: entry.public,
            execution: entry.execution,
        },
        origin,
        entry.result,
    );
    body.instance = Some(entry.method.instance());
    body.storage = Some(storage::Facts::entry(body.root_site()));
    resumption::frame(&facts.types, &mut body, entry, 0)?;
    facts
        .aggregates
        .prepare(&mut facts.types, body.locals[0].ty)?;
    facts.aggregates.prepare(&mut facts.types, body.result)?;
    resumption::cleanup_free_protocol(facts, &body, TypeId::UNIT)?;
    let context = super::machine::add_context(&facts.types, &mut body)?;
    let stages = stages(facts, &mut body, entry)?;
    let graph = Graph::new(stages.len())?;
    let slots = generate(facts, &mut body, entry, guards, context, graph, &stages)?;
    finish_poll(
        facts,
        body,
        contract,
        entry,
        origin,
        Identity::CompilerCleanup {
            instance: entry.method.instance(),
            evidence: Box::new(Evidence {
                frame: entry.frame,
                ready: entry.ready,
                pending: entry.pending,
                stages,
                slots,
            }),
            guards,
        },
    )
}

fn stages(
    facts: &mut Declarations,
    body: &mut Body,
    entry: &Entry,
) -> Result<Box<[Stage]>, &'static str> {
    let (region, target) = facts
        .compiler_drop_application(entry.frame)?
        .ok_or("compiler cleanup lost its exact execution dropee")?;
    let capture = frame_capture(&facts.types, body, entry.frame)?;
    let place = dereference(&facts.types, body, capture)?;
    let poll_regions = poll_regions(&facts.types, body)?;
    let plan = compiler_cleanup_plan(facts, target)
        .map_err(|_| "compiler cleanup lost its sealed execution program")?;
    let children = facts.types.compiler_cleanup_children(entry.frame)?;
    facts.charge_caller_inputs(
        children.len(),
        children
            .len()
            .saturating_mul(size_of::<Stage>() + size_of::<u32>() + 1024),
    )?;
    let children = children.to_vec();
    let mut calls = HashMap::default();
    let mut stages = Vec::with_capacity(children.len());
    plan.for_each_operation(facts, |facts, path, op| {
        let AsyncCleanupOperation::Method(AsyncCleanupMethod::Asynchronous(item)) = op else {
            return Err("compiler cleanup requires its synchronous operation continuation");
        };
        let stage = index(stages.len())?;
        let storage = children
            .get(stage as usize)
            .copied()
            .ok_or("compiler cleanup lost its actual indexed child storage")?;
        let child = if let Some(&existing) = calls.get(&item) {
            existing
        } else {
            let actual = call_pair(facts, item, region, poll_regions)?;
            calls.insert(item, actual);
            actual
        };
        if child.opened.future != storage {
            return Err("compiler cleanup changed its actual selected child");
        }
        let (path, referent) = project_fields(facts, body, place, path)?;
        if !matches!(
            facts.types.kind(child.opened.reference),
            Some(Kind::Reference { mutable: true, referent: actual, .. }) if actual == referent
        ) {
            return Err("compiler cleanup child changed its actual projected receiver");
        }
        let field = project(
            body,
            Place::Projection(FRAME),
            ProjectionKind::FutureField(stage + 2),
            storage,
        )?;
        let result = result_local(body, entry.result)?;
        stages.push(Stage {
            child,
            field,
            result,
            path,
        });
        Ok(())
    })?;
    if stages.len() != children.len() {
        return Err("compiler cleanup omitted a sealed child coordinate");
    }
    Ok(stages.into_boxed_slice())
}

fn frame_capture(
    types: &Store,
    body: &mut Body,
    frame: TypeId,
) -> Result<ProjectionId, &'static str> {
    let &[capture] = super::super::framing::capture_types(types, frame)? else {
        return Err("compiler cleanup requires its exact single capture");
    };
    project(
        body,
        Place::Projection(FRAME),
        ProjectionKind::FutureField(1),
        capture,
    )
}

fn project(
    body: &mut Body,
    base: Place,
    kind: ProjectionKind,
    ty: TypeId,
) -> Result<ProjectionId, &'static str> {
    let id = ProjectionId(index(body.projections.len())?);
    body.projections.push(Projection { base, kind, ty });
    Ok(id)
}

fn dereference(
    types: &Store,
    body: &mut Body,
    reference: ProjectionId,
) -> Result<ProjectionId, &'static str> {
    let Some(Kind::Reference {
        mutable: true,
        referent,
        region,
    }) = types.kind(body.projections[reference.0 as usize].ty)
    else {
        return Err("compiler cleanup lost its actual unique reference");
    };
    project(
        body,
        Place::Projection(reference),
        ProjectionKind::Dereference {
            mutable: true,
            region,
        },
        referent,
    )
}

fn project_fields(
    facts: &Declarations,
    body: &mut Body,
    root: ProjectionId,
    path: &[(Selection, TypeId)],
) -> Result<(Box<[ProjectionId]>, TypeId), &'static str> {
    facts.charge_caller_inputs(
        path.len(),
        path.len()
            .saturating_mul(size_of::<Projection>() + size_of::<ProjectionId>()),
    )?;
    let mut parent = root;
    let mut projections = Vec::with_capacity(path.len());
    for &(field, ty) in path {
        parent = project(
            body,
            Place::Projection(parent),
            ProjectionKind::Field(field),
            ty,
        )?;
        projections.push(parent);
    }
    let ty = body.projections[parent.0 as usize].ty;
    Ok((projections.into_boxed_slice(), ty))
}

fn result_local(body: &mut Body, ty: TypeId) -> Result<LocalId, &'static str> {
    let id = LocalId(index(body.locals.len())?);
    body.locals.push(Local {
        scope: scopes::Id(0),
        storage_parent: Some(CONTEXT),
        ty,
        kind: LocalKind::Binding,
        definition: None,
        mutable: false,
        source: body.root_site(),
    });
    Ok(id)
}

fn poll_regions(types: &Store, body: &Body) -> Result<[RegionId; 3], &'static str> {
    let Some(Kind::Reference {
        mutable: true,
        region: receiver,
        ..
    }) = types.kind(body.projections[0].ty)
    else {
        return Err("compiler cleanup lost its actual pin receiver");
    };
    let Some(Kind::Reference {
        mutable: true,
        region: context,
        referent,
    }) = types.kind(body.locals[CONTEXT.0 as usize].ty)
    else {
        return Err("compiler cleanup lost its actual Context reference");
    };
    let Some(Kind::Adt(_, args)) = types.kind(referent) else {
        return Err("compiler cleanup lost its actual Context nominal");
    };
    let mut args = types
        .arguments(args)
        .ok_or("compiler cleanup lost Context arguments")?;
    let (Some(Argument::Lifetime(cx)), None) = (args.next(), args.next()) else {
        return Err("compiler cleanup lost its actual Context lifetime");
    };
    Ok([receiver, context, cx])
}

fn call_pair(
    facts: &mut Declarations,
    item: Instance,
    region: RegionId,
    poll_regions: [RegionId; 3],
) -> Result<Child, &'static str> {
    let opened = open_async_cleanup_child(facts, item, region)?;
    facts.aggregates.prepare(&mut facts.types, opened.pin)?;
    let method = FutureMethod::compiler_child(facts, opened.future)?;
    let poll = method.instance();
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    let Some(Kind::FunctionItem { signature, .. }) = types.kind(poll.ty()) else {
        return Err("generated child lost its actual Future poll member");
    };
    pay(3, 3 * size_of::<RegionId>())?;
    let signature =
        Bound::new(poll_regions.to_vec()).signature_charged(types, signature, 0, &pay)?;
    Ok(Child {
        constructor: call(types, item, opened.signature)?,
        opened,
        poll: call(types, poll, signature)?,
    })
}

fn call(types: &Store, item: Instance, signature: TypeId) -> Result<Call, &'static str> {
    let Some(Kind::FunctionItem {
        item: declaration, ..
    }) = types.kind(item.ty())
    else {
        return Err("compiler cleanup call lost its actual selected declaration");
    };
    Ok(Call {
        item,
        definition: DefId(declaration.0),
        signature,
    })
}

#[derive(Clone, Copy)]
struct Dispatch {
    state: ValueId,
    running: ValueId,
    returned: ValueId,
}

fn generate(
    facts: &mut Declarations,
    body: &mut Body,
    entry: &Entry,
    guards: FutureGuards,
    context: ProjectionId,
    graph: Graph,
    stages: &[Stage],
) -> Result<Box<[u32]>, &'static str> {
    facts.prepare_opaque_storage()?;
    let mut emit = Emit {
        body,
        start: 0,
        owned_result: false,
    };
    let (codes, pending) = dispatch(&mut emit, graph, context, stages)?;
    let mut slots = Vec::with_capacity(stages.len());
    for ((offset, stage), &pending) in (0..).zip(stages).zip(&pending) {
        let root = ProjectionId(context.0 + 2);
        let at = initialize(facts, &mut emit, stage, root, codes.running)?;
        slots.push(at);
        emit.block(Terminator::Jump(graph.poll(offset)))?;
        let callee = emit.value(
            stage.child.poll.item.ty(),
            Rvalue::Function(stage.child.poll.definition),
        )?;
        let polled = super::poll_call(
            facts,
            &mut emit,
            callee,
            stage.child.poll.signature,
            stage.field,
            context,
        )?;
        let place = Place::Local(stage.result);
        emit.statement(Action::StorageLive(stage.result));
        emit.statement(Action::Store {
            place,
            value: polled,
        });
        let ready = emit.value(
            BOOL,
            Rvalue::IsVariant {
                place,
                variant: entry.ready,
            },
        )?;
        emit.statement(Action::StorageDead(stage.result));
        emit.block(Terminator::Branch {
            condition: ready,
            yes: graph.init(offset + 1),
            no: graph.pending(offset),
        })?;
        emit.state(pending);
        finish_state(&mut emit, entry.result, entry.pending, false)?;
    }
    emit.state(codes.returned);
    finish_state(&mut emit, entry.result, entry.ready, true)?;
    super::super::invalid_poll::append_with_ready(
        facts,
        emit.body,
        codes.state,
        codes.returned,
        guards,
        Some(entry.ready),
    )?;
    Ok(slots.into_boxed_slice())
}

fn dispatch(
    emit: &mut Emit<'_>,
    graph: Graph,
    context: ProjectionId,
    stages: &[Stage],
) -> Result<(Dispatch, Vec<ValueId>), &'static str> {
    let [state, dormant, running, returned, first_pending] = prelude(emit)?;
    emit.statement(Action::Project(context));
    for stage in stages {
        emit.statement(Action::Project(stage.field));
    }
    let mut pending = vec![first_pending];
    for ordinal in 1..graph.0 {
        pending.push(emit.number(u128::from(ordinal + 3))?);
    }
    let condition = emit.is(state, dormant)?;
    emit.block(Terminator::Branch {
        condition,
        yes: graph.init(0),
        no: BlockId(1),
    })?;
    for (index, &code) in (0..).zip(&pending) {
        let condition = emit.is(state, code)?;
        emit.block(Terminator::Branch {
            condition,
            yes: graph.poll(index),
            no: graph.after_resume_test(index),
        })?;
    }
    Ok((
        Dispatch {
            state,
            running,
            returned,
        },
        pending,
    ))
}

fn initialize(
    facts: &Declarations,
    emit: &mut Emit<'_>,
    stage: &Stage,
    root: ProjectionId,
    running: ValueId,
) -> Result<u32, &'static str> {
    emit.state(running);
    emit.statement(Action::Project(ProjectionId(root.0 - 1)));
    emit.statement(Action::Project(root));
    for &part in &stage.path {
        emit.statement(Action::Project(part));
    }
    let endpoint = stage.path.last().copied().unwrap_or(root);
    let child = stage.child.opened;
    let callee = emit.value(
        stage.child.constructor.item.ty(),
        Rvalue::Function(stage.child.constructor.definition),
    )?;
    let borrowed = emit.value(
        child.reference,
        Rvalue::Borrow {
            place: Place::Projection(endpoint),
            kind: BorrowKind::Immediate,
        },
    )?;
    let fields = emit.arguments(&[borrowed])?;
    let pinned = emit.value(
        child.pin,
        Rvalue::Aggregate {
            variant: None,
            fields,
        },
    )?;
    let arguments = emit.arguments(&[pinned])?;
    let value = emit.value(
        child.opaque,
        Rvalue::Call {
            signature: stage.child.constructor.signature,
            callee,
            arguments,
        },
    )?;
    if crate::body::drops::values::needs_output(facts, child.future)? {
        crate::body::drops::values::generated_birth(emit.body, value, None)?;
    }
    let at = index(emit.body.statements.len())?;
    emit.statement(Action::Store {
        place: Place::Projection(stage.field),
        value,
    });
    Ok(at)
}

fn finish_state(
    emit: &mut Emit<'_>,
    ty: TypeId,
    variant: VariantId,
    complete: bool,
) -> Result<(), &'static str> {
    let unit = complete
        .then(|| emit.value(TypeId::UNIT, Rvalue::Unit))
        .transpose()?;
    let fields = emit.arguments(unit.as_slice())?;
    let output = emit.value(
        ty,
        Rvalue::Aggregate {
            variant: Some(variant),
            fields,
        },
    )?;
    crate::body::build::finish_factory_through(emit.body, emit.start, output, Some(CONTEXT))?;
    emit.start = index(emit.body.statements.len())?;
    Ok(())
}

impl Evidence {
    pub(in crate::body::coroutines) fn initializes(
        &self,
        body: &Body,
        place: Place,
        location: storage::Location,
    ) -> bool {
        let (Place::Projection(field), storage::Location::At { block, before }) = (place, location)
        else {
            return false;
        };
        let Ok(i) = self
            .stages
            .binary_search_by_key(&field.0, |stage| stage.field.0)
        else {
            return false;
        };
        let Ok(graph) = Graph::new(self.stages.len()) else {
            return false;
        };
        let Ok(i_u32) = index(i) else {
            return false;
        };
        if Some(&before) != self.slots.get(i) || block != graph.init(i_u32) {
            return false;
        }
        matches!(body.statements.get(before as usize).map(|statement| statement.action),
            Some(Action::Store { place: target, .. }) if target == place)
    }
}

pub(in crate::body::coroutines) fn validate(
    types: &Store,
    body: &Body,
    permit: &super::Permit,
    witness: &Evidence,
    guards: FutureGuards,
) -> Result<(), &'static str> {
    let graph = Graph::new(witness.stages.len())?;
    if types.compiler_cleanup_frame(permit.future()) != Some(true)
        || body.source != permit.source()
        || body.instance != permit.instance()
        || body.const_context
        || body.place_type(Place::Projection(FRAME)) != Some(witness.frame)
        || witness.slots.len() != witness.stages.len()
        || !matches!(body.owner, Owner::FutureEntry { key, signature, execution }
            if Some(key) == permit.entry() && signature == permit.public && execution == permit.execution)
    {
        return Err("compiler cleanup changed its actual future, origin or ABI");
    }
    require_branch(body, BlockId(0), graph.init(0), BlockId(1))?;
    for ((i, stage), &store) in (0..).zip(&witness.stages).zip(&witness.slots) {
        require_stage(types, body, witness, graph, (i, stage, store))?;
    }
    require_return(body, graph.done(), witness.ready)?;
    let state = checked_state(body, 5, |value| {
        matches!(value, Rvalue::Read(Place::Projection(super::STATE)))
    })?;
    let returned = checked_state(body, 8, |value| {
        matches!(value, Rvalue::Scalar(id)
            if matches!(body.scalars.get(id.0 as usize), Some(crate::sema::model::Scalar::Integer(2))))
    })?;
    super::super::invalid_poll::validate_with_ready(
        types,
        body,
        graph.invalid().0,
        state,
        returned,
        guards,
        Some(witness.ready),
    )
}

fn require_stage(
    types: &Store,
    body: &Body,
    witness: &Evidence,
    graph: Graph,
    (i, stage, store): (u32, &Stage, u32),
) -> Result<(), &'static str> {
    require_branch(
        body,
        BlockId(i + 1),
        graph.poll(i),
        graph.after_resume_test(i),
    )?;
    let init = body
        .blocks
        .get(graph.init(i).0 as usize)
        .ok_or("compiler cleanup lost initialization")?;
    if init.terminator != Terminator::Jump(graph.poll(i))
        || init.end.checked_sub(1) != Some(store)
        || !matches!(body.statements.get(store as usize).map(|statement| statement.action),
            Some(Action::Store { place: Place::Projection(field), value })
                if field == stage.field && requires_call(body, value, stage.child.constructor))
    {
        return Err("compiler cleanup changed its initial child construction");
    }
    let field = body
        .projections
        .get(stage.field.0 as usize)
        .ok_or("compiler cleanup lost child field")?;
    if field.ty != stage.child.opened.future
        || super::super::framing::field(types, body, field)? != i + 2
    {
        return Err("compiler cleanup changed its permanent child field");
    }
    let condition = require_branch(body, graph.poll(i), graph.init(i + 1), graph.pending(i))?;
    let block = &body.blocks[graph.poll(i).0 as usize];
    if !matches!(body.values.get(condition.0 as usize).map(|value| value.kind),
        Some(Rvalue::IsVariant { place: Place::Local(local), variant })
            if local == stage.result && variant == witness.ready)
        || !body.statements(block).iter().any(|statement| {
            matches!(statement.action, Action::Store { place: Place::Local(local), value }
                if local == stage.result && requires_call(body, value, stage.child.poll))
        })
    {
        return Err("compiler cleanup changed its selected child poll");
    }
    require_return(body, graph.pending(i), witness.pending)
}

fn require_branch(
    body: &Body,
    block: BlockId,
    yes: BlockId,
    no: BlockId,
) -> Result<ValueId, &'static str> {
    match body
        .blocks
        .get(block.0 as usize)
        .map(|block| block.terminator)
    {
        Some(Terminator::Branch {
            condition,
            yes: actual_yes,
            no: actual_no,
        }) if (yes, no) == (actual_yes, actual_no) => Ok(condition),
        _ => Err("compiler cleanup changed its generated dispatch"),
    }
}

fn requires_call(body: &Body, output: ValueId, call: Call) -> bool {
    let Some(Rvalue::Call {
        signature, callee, ..
    }) = body.values.get(output.0 as usize).map(|value| value.kind)
    else {
        return false;
    };
    signature == call.signature && body.values.get(callee.0 as usize).is_some_and(|value| {
        value.ty == call.item.ty()
            && matches!(value.kind, Rvalue::Function(definition) if definition == call.definition)
    })
}

fn require_return(body: &Body, block: BlockId, variant: VariantId) -> Result<(), &'static str> {
    let Some(Terminator::Return(value)) = body
        .blocks
        .get(block.0 as usize)
        .map(|block| block.terminator)
    else {
        return Err("compiler cleanup lost its generated return");
    };
    if !body.values.get(value.0 as usize).is_some_and(|value| {
        value.ty == body.result && matches!(value.kind, Rvalue::Aggregate { variant: Some(actual), .. } if actual == variant)
    }) {
        return Err("compiler cleanup changed its generated Poll variant");
    }
    Ok(())
}

fn checked_state(
    body: &Body,
    at: usize,
    check: impl FnOnce(Rvalue) -> bool,
) -> Result<ValueId, &'static str> {
    let Some(Action::Evaluate(id)) = body.statements.get(at).map(|statement| statement.action)
    else {
        return Err("compiler cleanup lost its actual state input");
    };
    if !body
        .values
        .get(id.0 as usize)
        .is_some_and(|value| check(value.kind))
    {
        return Err("compiler cleanup changed its actual state input");
    }
    Ok(id)
}
