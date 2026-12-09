//! Poll the actual checked child cleanup in its permanent frame coordinate.
mod case_graph;
mod tails;
mod unwind;
use super::{
    BOOL, CONTEXT, Constructed, Emit, FRAME, Identity, LocalId, Owner, Place, ProjectionId,
    ValueId, checked_application, finish_poll, index, prelude, resumption,
};
use crate::{
    body::{
        instantiate::Materialized,
        ir::{
            Action, BinaryOperands, BlockId, Body, BorrowKind, Local, LocalKind, Projection,
            ProjectionKind, Rvalue, Terminator, VariantId,
        },
        regions::{self, Contract},
        scopes, storage,
    },
    lex::token::Punctuation,
    resolve::model::DefId,
    sema::{
        compiler_items::{
            AsyncCleanupMethod, AsyncCleanupOperation, AsyncCleanupPlace, AsyncCleanupRecipe,
            FutureGuards, OpenedAsyncCleanupChild, compiler_cleanup_plan, open_async_cleanup_child,
            sync_cleanup_field,
        },
        coroutine_methods::{Entry, FutureMethod},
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
    capture: Capture,
    field: ProjectionId,
    result: LocalId,
    path: Box<[ProjectionId]>,
    before: Box<[SyncStep]>,
}

struct SyncStep {
    call: Call,
    reference: TypeId,
    path: Box<[ProjectionId]>,
}

#[derive(Clone, Copy)]
struct Capture {
    field: ProjectionId,
    local: LocalId,
    root: ProjectionId,
}

struct Program {
    capture_field: ProjectionId,
    parked: Option<ProjectionId>,
    stages: Box<[Stage]>,
    tail: Box<[SyncStep]>,
    tail_capture: Option<Capture>,
    selection: Option<case_graph::Schedule>,
}

impl Program {
    fn sync_group(&self, index: usize) -> Result<&[SyncStep], &'static str> {
        if let Some(stage) = self.stages.get(index) {
            return Ok(&stage.before);
        }
        if index == self.stages.len() {
            return Ok(&self.tail);
        }
        Err("compiler cleanup lost its checked synchronous group")
    }

    fn parked(&self) -> Result<ProjectionId, &'static str> {
        self.parked.ok_or("compiler cleanup lost its parked dropee")
    }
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
    program: Program,
    slots: Box<[u32]>,
    selected: Option<Box<case_graph::Evidence>>,
    unwind: Option<Box<unwind::Evidence>>,
}

pub(crate) fn build(
    facts: &mut Declarations,
    application: Materialized,
    entry: &Entry,
    guards: FutureGuards,
) -> Result<Constructed, &'static str> {
    let (original, mut contract, origin, captures) =
        checked_application(facts, application, entry)?;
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
    let mut loans = ShortLoans::new(facts, &mut contract)?;
    let program = prepare_program(facts, &mut body, entry, &mut loans)?;
    let abort = facts.panic_strategy == crate::support::runtime_checks::PanicStrategy::Abort;
    let (slots, selected, unwind) = if let Some(schedule) = &program.selection {
        let selected = if abort {
            case_graph::generate_abort(
                facts, &mut body, entry, guards, context, &program, schedule,
            )?
        } else {
            case_graph::generate_unwind(
                facts,
                &mut body,
                entry,
                guards,
                context,
                (&program, schedule),
                &mut loans,
            )?
        };
        (Box::new([]) as Box<[u32]>, Some(Box::new(selected)), None)
    } else if abort {
        let graph = Graph::new(program.stages.len())?;
        (
            generate(facts, &mut body, entry, guards, context, graph, &program)?,
            None,
            None,
        )
    } else {
        let unwind = unwind::generate(
            facts, &mut body, entry, guards, context, &program, &mut loans,
        )?;
        (Box::new([]) as Box<[u32]>, None, Some(Box::new(unwind)))
    };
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
                program,
                slots,
                selected,
                unwind,
            }),
            guards,
        },
    )
}

fn prepare_program(
    facts: &mut Declarations,
    body: &mut Body,
    entry: &Entry,
    loans: &mut ShortLoans<'_>,
) -> Result<Program, &'static str> {
    let (region, target) = facts
        .compiler_drop_application(entry.frame)?
        .ok_or("compiler cleanup lost its exact execution dropee")?;
    let capture_field = frame_capture(&facts.types, body, entry.frame)?;
    let context_input = context_lifetime(&facts.types, body)?;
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
    let (parked, mut selection) = cleanup_routes(facts, body, capture_field, plan.parts().1)?;
    let mut calls = ChildCalls {
        region,
        context_input,
        by_item: HashMap::default(),
    };
    let mut stages = Vec::with_capacity(children.len());
    let mut before = Vec::new();
    let mut active = None;
    plan.for_each_operation(facts, |facts, path, op| {
        if let AsyncCleanupOperation::Choice(choice) = op {
            return selection
                .as_mut()
                .ok_or("variant cleanup lacks its selected schedule")?
                .choice(facts, body, path, choice);
        }
        let AsyncCleanupOperation::Method(AsyncCleanupMethod::Asynchronous(item)) = op else {
            // Branched and exceptional paths can run synchronous steps without
            // transferring the exclusive capture out of its frame coordinate.
            let root = if let Some(root) = parked {
                root
            } else {
                active_capture(&facts.types, body, capture_field, &mut active)?.root
            };
            if let Some(selection) = &mut selection {
                selection.step(
                    facts,
                    case_graph::Step::Sync {
                        group: stages.len(),
                        index: before.len(),
                    },
                )?;
            }
            facts.charge_caller_inputs(1, size_of::<SyncStep>() + 256)?;
            let borrow = loans.allocate(facts)?;
            let (path, referent) = project_fields(facts, body, root, path)?;
            before.push(sync_step(facts, path, op, referent, borrow)?);
            return Ok(());
        };
        let capture = active_capture(&facts.types, body, capture_field, &mut active)?;
        let (path, referent) = project_fields(facts, body, capture.root, path)?;
        if let Some(selection) = &mut selection {
            selection.step(facts, case_graph::Step::Child(stages.len()))?;
        }
        let stage = index(stages.len())?;
        let storage = children
            .get(stage as usize)
            .copied()
            .ok_or("compiler cleanup lost its actual indexed child storage")?;
        let child = calls.open(facts, loans, item, storage, referent)?;
        let field = project(
            body,
            Place::Projection(FRAME),
            ProjectionKind::FutureField(stage + 2),
            storage,
        )?;
        let result = result_local(body, entry.result)?;
        stages.push(Stage {
            child,
            capture,
            field,
            result,
            path,
            before: std::mem::take(&mut before).into_boxed_slice(),
        });
        active = None;
        Ok(())
    })?;
    if stages.len() != children.len() {
        return Err("compiler cleanup omitted a sealed child coordinate");
    }
    Ok(Program {
        capture_field,
        parked,
        stages: stages.into_boxed_slice(),
        tail: before.into_boxed_slice(),
        tail_capture: active,
        selection: selection.map(case_graph::Builder::finish).transpose()?,
    })
}

fn cleanup_routes(
    facts: &Declarations,
    body: &mut Body,
    capture: ProjectionId,
    recipes: &[(TypeId, AsyncCleanupRecipe)],
) -> Result<(Option<ProjectionId>, Option<case_graph::Builder>), &'static str> {
    let variants = recipes
        .iter()
        .any(|(_, recipe)| matches!(recipe, AsyncCleanupRecipe::Variants { .. }));
    let parked = (variants
        || facts.panic_strategy != crate::support::runtime_checks::PanicStrategy::Abort)
        .then(|| parked_root(&facts.types, body, capture))
        .transpose()?;
    let selection = parked.filter(|_| variants).map(case_graph::Builder::new);
    Ok((parked, selection))
}

struct ChildCalls {
    region: RegionId,
    context_input: RegionId,
    by_item: HashMap<Instance, ChildMembers>,
}

impl ChildCalls {
    fn open(
        &mut self,
        facts: &mut Declarations,
        loans: &mut ShortLoans<'_>,
        item: Instance,
        storage: TypeId,
        referent: TypeId,
    ) -> Result<Child, &'static str> {
        let child = if let Some(&existing) = self.by_item.get(&item) {
            existing
        } else {
            let actual = child_members(facts, item, self.region)?;
            self.by_item.insert(item, actual);
            actual
        };
        let child = open_poll_call(facts, loans, child, self.context_input)?;
        if child.opened.future != storage {
            return Err("compiler cleanup changed its actual selected child");
        }
        if !matches!(
            facts.types.kind(child.opened.reference),
            Some(Kind::Reference { mutable: true, referent: actual, .. }) if actual == referent
        ) {
            return Err("compiler cleanup child changed its actual projected receiver");
        }
        Ok(child)
    }
}

fn sync_step(
    facts: &mut Declarations,
    path: Box<[ProjectionId]>,
    operation: AsyncCleanupOperation,
    referent: TypeId,
    region: RegionId,
) -> Result<SyncStep, &'static str> {
    let call = match operation {
        AsyncCleanupOperation::Glue(target) if target == referent => {
            let selected = sync_cleanup_field(facts, target, region)?;
            Call {
                item: Instance::new(&facts.types, selected.callable)?,
                definition: selected.member,
                signature: selected.signature,
            }
        }
        AsyncCleanupOperation::Method(AsyncCleanupMethod::Synchronous(item)) => {
            let (types, payments) = facts.caller_input_store()?;
            let Some(Kind::FunctionItem { signature, .. }) = types.kind(item.ty()) else {
                return Err("compiler cleanup lost its selected synchronous method");
            };
            let pay = |work, bytes| payments.charge(work, bytes);
            pay(1, size_of::<RegionId>())?;
            let opened = Bound::new(vec![region]).signature_charged(types, signature, 0, &pay)?;
            call(types, item, opened)?
        }
        _ => return Err("compiler cleanup selected another synchronous field operation"),
    };
    let Some(Kind::Function {
        parameters,
        result: TypeId::UNIT,
        ..
    }) = facts.types.kind(call.signature)
    else {
        return Err("compiler cleanup lost its actual synchronous call");
    };
    let Some(&[reference]) = facts.types.list(parameters) else {
        return Err("compiler cleanup lost its actual synchronous receiver");
    };
    if !matches!(facts.types.kind(reference), Some(Kind::Reference { mutable: true, referent: actual, region: lifetime }) if actual == referent && lifetime == region)
    {
        return Err("compiler cleanup changed the synchronous field borrow");
    }
    Ok(SyncStep {
        call,
        reference,
        path,
    })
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

fn capture_binding(
    types: &Store,
    body: &mut Body,
    field: ProjectionId,
) -> Result<Capture, &'static str> {
    let capture = body
        .projections
        .get(field.0 as usize)
        .ok_or("compiler cleanup lost its capture coordinate")?
        .ty;
    let Some(Kind::Reference {
        mutable: true,
        referent,
        region,
    }) = types.kind(capture)
    else {
        return Err("compiler cleanup lost its actual exclusive capture type");
    };
    // This reference owns its loan of the caller's dropee. Move the reference
    // itself into the local before lending a field to a child. Projecting
    // through the poll receiver would incorrectly shorten the dropee loan.
    let local = result_local(body, capture)?;
    let root = project(
        body,
        Place::Local(local),
        ProjectionKind::Dereference {
            mutable: true,
            region,
        },
        referent,
    )?;
    Ok(Capture { field, local, root })
}

fn active_capture(
    types: &Store,
    body: &mut Body,
    field: ProjectionId,
    active: &mut Option<Capture>,
) -> Result<Capture, &'static str> {
    if let Some(capture) = *active {
        return Ok(capture);
    }
    let capture = capture_binding(types, body, field)?;
    *active = Some(capture);
    Ok(capture)
}

fn parked_root(
    types: &Store,
    body: &mut Body,
    field: ProjectionId,
) -> Result<ProjectionId, &'static str> {
    let Some(Kind::Reference {
        mutable: true,
        referent,
        region,
    }) = types.kind(body.projections[field.0 as usize].ty)
    else {
        return Err("compiler cleanup lost its parked unique reference");
    };
    project(
        body,
        Place::Projection(field),
        ProjectionKind::Dereference {
            mutable: true,
            region,
        },
        referent,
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

impl From<AsyncCleanupPlace> for ProjectionKind {
    fn from(place: AsyncCleanupPlace) -> Self {
        match place {
            AsyncCleanupPlace::Field(field) => Self::Field(field),
            AsyncCleanupPlace::Element(index) => Self::ConstantIndex(index),
            AsyncCleanupPlace::BoxContent => Self::BoxDereference,
        }
    }
}

fn project_fields(
    facts: &Declarations,
    body: &mut Body,
    root: ProjectionId,
    path: &[(AsyncCleanupPlace, TypeId)],
) -> Result<(Box<[ProjectionId]>, TypeId), &'static str> {
    facts.charge_caller_inputs(
        path.len(),
        path.len()
            .saturating_mul(size_of::<Projection>() + size_of::<ProjectionId>()),
    )?;
    let mut parent = root;
    let mut projections = Vec::with_capacity(path.len());
    for &(field, ty) in path {
        parent = project(body, Place::Projection(parent), field.into(), ty)?;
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

fn context_lifetime(types: &Store, body: &Body) -> Result<RegionId, &'static str> {
    let Some(Kind::Reference {
        mutable: true,
        referent,
        ..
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
    Ok(cx)
}

/// Generated borrows are private to this concrete poll contract. Semantic
/// body numbering does not include the retained, materialized proof's aliases.
struct ShortLoans<'a> {
    next: u32,
    contract: &'a mut Contract,
}

impl<'a> ShortLoans<'a> {
    fn new(facts: &Declarations, contract: &'a mut Contract) -> Result<Self, &'static str> {
        let source = contract
            .source
            .source()
            .ok_or("compiler cleanup lacks its actual source owner")?;
        let mut next = facts.body_regions.frontier(source)?;
        let count = contract
            .proofs
            .len()
            .saturating_add(contract.obligations.len());
        facts.charge_caller_inputs(count, 0)?;
        for proof in &contract.proofs {
            next = next.max(proof.proof.regions.end);
        }
        for obligation in &contract.obligations {
            if let regions::Kind::Variable { id, .. } = obligation.kind {
                next = next.max(id.0.saturating_add(1));
            }
        }
        Ok(Self { next, contract })
    }

    fn allocate(&mut self, facts: &Declarations) -> Result<RegionId, &'static str> {
        let id = RegionId(self.next);
        self.next = self
            .next
            .checked_add(1)
            .filter(|next| *next < RegionId::ERASED.0)
            .ok_or("async cleanup call loan inventory exhausted")?;
        let obligations = &mut self.contract.obligations;
        let growth = crate::support::retained::Growth::vector::<regions::Obligation>(
            obligations.len(),
            obligations.capacity(),
            1,
        );
        facts.charge_caller_inputs(growth.work.saturating_add(1), growth.bytes)?;
        obligations.push(regions::Obligation {
            source: self.contract.source.into(),
            kind: regions::Kind::Variable {
                id,
                needs_provenance: true,
            },
        });
        Ok(id)
    }
}

#[derive(Clone, Copy)]
struct ChildMembers {
    constructor: Call,
    opened: OpenedAsyncCleanupChild,
    poll: Instance,
}

fn child_members(
    facts: &mut Declarations,
    item: Instance,
    region: RegionId,
) -> Result<ChildMembers, &'static str> {
    let opened = open_async_cleanup_child(facts, item, region)?;
    facts.aggregates.prepare(&mut facts.types, opened.pin)?;
    let poll = FutureMethod::compiler_child(facts, opened.future)?.instance();
    Ok(ChildMembers {
        constructor: call(&facts.types, item, opened.signature)?,
        opened,
        poll,
    })
}

fn open_poll_call(
    facts: &mut Declarations,
    loans: &mut ShortLoans<'_>,
    child: ChildMembers,
    context: RegionId,
) -> Result<Child, &'static str> {
    let poll = child.poll;
    let receiver = loans.allocate(facts)?;
    let context_loan = loans.allocate(facts)?;
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    let Some(Kind::FunctionItem { signature, .. }) = types.kind(poll.ty()) else {
        return Err("generated child lost its actual Future poll member");
    };
    pay(3, 3 * size_of::<RegionId>())?;
    let signature = Bound::new(vec![receiver, context_loan, context])
        .signature_charged(types, signature, 0, &pay)?;
    Ok(Child {
        constructor: child.constructor,
        opened: child.opened,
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
    program: &Program,
) -> Result<Box<[u32]>, &'static str> {
    facts.prepare_opaque_storage()?;
    let mut emit = Emit {
        body,
        start: 0,
        owned_result: false,
    };
    let stages = &program.stages;
    let (codes, pending) = dispatch(
        &mut emit,
        context,
        stages,
        graph.init(0),
        graph.invalid(),
        program.capture_field,
        |i| graph.poll(i),
    )?;
    let mut slots = Vec::with_capacity(stages.len());
    let mut needs = crate::types::destruction::NeedsDrop::sparse_ordinary(
        facts
            .destructors
            .implementations()
            .iter()
            .map(|implementation| implementation.item),
    );
    for ((offset, stage), &pending) in (0..).zip(stages).zip(&pending) {
        let owned = async_region_inventory(facts, &mut needs, stage)?;
        let at = initialize(&mut emit, stage, codes.running, owned)?;
        slots.push(at);
        emit.block(Terminator::Jump(graph.poll(offset)))?;
        abort_poll(
            facts,
            &mut emit,
            entry,
            stage,
            context,
            (graph.init(offset + 1), graph.pending(offset)),
        )?;
        emit.state(pending);
        finish_state(&mut emit, entry.result, entry.pending, false)?;
    }
    if let Some(capture) = program.tail_capture {
        capture.take(&mut emit);
        execute_sync(&mut emit, capture.root, &program.tail)?;
        capture.save(&mut emit);
    } else if !program.tail.is_empty() {
        return Err("linear cleanup tail lost its exclusive capture");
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

fn abort_poll(
    facts: &mut Declarations,
    emit: &mut Emit<'_>,
    entry: &Entry,
    stage: &Stage,
    context: ProjectionId,
    (yes, no): (BlockId, BlockId),
) -> Result<(), &'static str> {
    let callee = emit.value(
        stage.child.poll.item.ty(),
        Rvalue::Function(stage.child.poll.definition),
    )?;
    let polled = super::poll_call(
        facts,
        emit,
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
        yes,
        no,
    })
}

fn async_region_inventory(
    facts: &Declarations,
    needs: &mut crate::types::destruction::NeedsDrop,
    stage: &Stage,
) -> Result<bool, &'static str> {
    let ty = stage.child.opened.opaque;
    let first = needs.steps;
    needs.settle_cleanup_free_child(&facts.types, &facts.aggregates, ty)?;
    let owned = needs.demand(&facts.types, &facts.aggregates, ty)?;
    facts.charge_caller_inputs(needs.steps.saturating_sub(first), 0)?;
    Ok(owned)
}

fn dispatch(
    emit: &mut Emit<'_>,
    context: ProjectionId,
    stages: &[Stage],
    first: BlockId,
    invalid: BlockId,
    capture: ProjectionId,
    poll: impl Fn(u32) -> BlockId,
) -> Result<(Dispatch, Vec<ValueId>), &'static str> {
    let [state, dormant, running, returned, first_pending] = prelude(emit)?;
    emit.statement(Action::Project(context));
    for stage in stages {
        emit.statement(Action::Project(stage.field));
    }
    emit.statement(Action::Project(capture));
    let mut pending = vec![first_pending];
    let count = index(stages.len())?;
    for ordinal in 1..count {
        pending.push(emit.number(u128::from(ordinal + 3))?);
    }
    let condition = emit.is(state, dormant)?;
    emit.block(Terminator::Branch {
        condition,
        yes: first,
        no: BlockId(1),
    })?;
    for (index, &code) in (0..).zip(&pending) {
        let condition = emit.is(state, code)?;
        emit.block(Terminator::Branch {
            condition,
            yes: poll(index),
            no: if index + 1 < count {
                BlockId(index + 2)
            } else {
                invalid
            },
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
    emit: &mut Emit<'_>,
    stage: &Stage,
    running: ValueId,
    owned: bool,
) -> Result<u32, &'static str> {
    emit.state(running);
    let capture = stage.capture;
    capture.take(emit);
    execute_sync(emit, capture.root, &stage.before)?;
    construct_taken(emit, stage, owned)
}

fn child_constructor(
    emit: &mut Emit<'_>,
    stage: &Stage,
    running: ValueId,
    owned: bool,
) -> Result<u32, &'static str> {
    emit.state(running);
    stage.capture.take(emit);
    construct_taken(emit, stage, owned)
}

fn construct_taken(emit: &mut Emit<'_>, stage: &Stage, owned: bool) -> Result<u32, &'static str> {
    let capture = stage.capture;
    let endpoint = project_path(emit, capture.root, &stage.path);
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
    if owned {
        crate::body::drops::values::generated_birth(emit.body, value, None)?;
    }
    let at = index(emit.body.statements.len())?;
    emit.statement(Action::Store {
        place: Place::Projection(stage.field),
        value,
    });
    capture.save(emit);
    Ok(at)
}

impl Capture {
    fn take(self, emit: &mut Emit<'_>) {
        emit.statement(Action::StorageLive(self.local));
        emit.statement(Action::FutureTake {
            projection: self.field,
            target: self.local,
        });
    }

    fn save(self, emit: &mut Emit<'_>) {
        emit.statement(Action::FutureSave {
            projection: self.field,
            source: self.local,
        });
        emit.statement(Action::StorageDead(self.local));
    }
}

fn project_path(emit: &mut Emit<'_>, root: ProjectionId, path: &[ProjectionId]) -> ProjectionId {
    emit.statement(Action::Project(root));
    for &part in path {
        emit.statement(Action::Project(part));
    }
    path.last().copied().unwrap_or(root)
}

fn execute_sync(
    emit: &mut Emit<'_>,
    root: ProjectionId,
    steps: &[SyncStep],
) -> Result<(), &'static str> {
    for step in steps {
        let endpoint = project_path(emit, root, &step.path);
        let callee = emit.value(step.call.item.ty(), Rvalue::Function(step.call.definition))?;
        let borrowed = emit.value(
            step.reference,
            Rvalue::Borrow {
                place: Place::Projection(endpoint),
                kind: BorrowKind::Immediate,
            },
        )?;
        let arguments = emit.arguments(&[borrowed])?;
        emit.value(
            TypeId::UNIT,
            Rvalue::Call {
                signature: step.call.signature,
                callee,
                arguments,
            },
        )?;
    }
    Ok(())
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
    pub(in crate::body::coroutines) fn parks_capture(
        &self,
        projection: ProjectionId,
        local: LocalId,
    ) -> bool {
        projection == self.program.capture_field
            && (self
                .program
                .stages
                .binary_search_by_key(&local.0, |stage| stage.capture.local.0)
                .is_ok()
                || self
                    .program
                    .tail_capture
                    .is_some_and(|capture| capture.local == local))
    }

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
            .program
            .stages
            .binary_search_by_key(&field.0, |stage| stage.field.0)
        else {
            return false;
        };
        if let Some(unwind) = &self.unwind {
            return unwind.initializes(body, field, i, block, before);
        }
        if let Some(selected) = &self.selected {
            return selected.initializes(body, field, i, block, before);
        }
        let Ok(graph) = Graph::new(self.program.stages.len()) else {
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
    if types.compiler_cleanup_frame(permit.future()) != Some(true)
        || body.source != permit.source()
        || body.instance != permit.instance()
        || body.const_context
        || body.place_type(Place::Projection(FRAME)) != Some(witness.frame)
        || !matches!(body.owner, Owner::FutureEntry { key, signature, execution }
            if Some(key) == permit.entry() && signature == permit.public && execution == permit.execution)
    {
        return Err("compiler cleanup changed its actual future, origin or ABI");
    }
    if let Some(unwind) = &witness.unwind {
        return unwind.validate(types, body, witness, guards);
    }
    if let Some(selected) = &witness.selected {
        return selected.validate(types, body, witness, guards);
    }
    let graph = Graph::new(witness.program.stages.len())?;
    if witness.slots.len() != witness.program.stages.len() {
        return Err("compiler cleanup lost a checked child initializer");
    }
    let state = checked_state(body, 5, |value| {
        matches!(value, Rvalue::Read(Place::Projection(super::STATE)))
    })?;
    let first = require_branch(body, BlockId(0), graph.init(0), BlockId(1))?;
    require_state_test(body, first, state, 0)?;
    for ((i, stage), &store) in (0..).zip(&witness.program.stages).zip(&witness.slots) {
        require_stage(types, body, witness, graph, state, (i, stage, store))?;
    }
    require_return(body, graph.done(), witness.ready)?;
    if let Some(capture) = witness.program.tail_capture {
        require_capture(types, body, witness, capture)?;
    }
    require_sync_calls(body, graph.done(), &witness.program.tail, None)?;
    require_state_write(body, graph.done(), 2)?;
    require_park_inventory(body, witness, true)?;
    let returned = checked_state(body, 8, |value| code(body, value) == Some(2))?;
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
    discriminant: ValueId,
    (i, stage, store): (u32, &Stage, u32),
) -> Result<(), &'static str> {
    let resume = require_branch(
        body,
        BlockId(i + 1),
        graph.poll(i),
        graph.after_resume_test(i),
    )?;
    require_state_test(body, resume, discriminant, u128::from(i + 3))?;
    require_abort_child(
        types,
        body,
        witness,
        PollLane {
            init: graph.init(i),
            poll: graph.poll(i),
            pending: graph.pending(i),
            after: graph.init(i + 1),
        },
        (i, stage, store),
        &stage.before,
    )
}

#[derive(Clone, Copy)]
struct PollLane {
    init: BlockId,
    poll: BlockId,
    pending: BlockId,
    after: BlockId,
}

fn require_abort_child(
    types: &Store,
    body: &Body,
    witness: &Evidence,
    lane: PollLane,
    (i, stage, store): (u32, &Stage, u32),
    prefix: &[SyncStep],
) -> Result<(), &'static str> {
    require_state_write(body, lane.init, 1)?;
    let capture = stage.capture;
    require_capture(types, body, witness, capture)?;
    let init_block = body
        .blocks
        .get(lane.init.0 as usize)
        .ok_or("compiler cleanup lost its actual capture transfer block")?;
    let before = init_block.start as usize + 1;
    if !matches!(body.statements.get(before..before + 2),
        Some([live, take]) if live.action == Action::StorageLive(capture.local)
            && take.action == (Action::FutureTake { projection: capture.field, target: capture.local }))
    {
        return Err("compiler cleanup changed its actual capture transfer before borrowing");
    }
    require_sync_calls(body, lane.init, prefix, Some(stage.child.constructor))?;
    let init = body
        .blocks
        .get(lane.init.0 as usize)
        .ok_or("compiler cleanup lost initialization")?;
    if init.terminator != Terminator::Jump(lane.poll)
        || init.end.checked_sub(3) != Some(store)
        || !matches!(body.statements.get((store + 1) as usize..(store + 3) as usize),
            Some([save, dead]) if save.action == (Action::FutureSave {
                projection: capture.field, source: capture.local,
            }) && dead.action == Action::StorageDead(capture.local))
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
    let condition = require_branch(body, lane.poll, lane.after, lane.pending)?;
    let block = &body.blocks[lane.poll.0 as usize];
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
    require_state_write(body, lane.pending, u128::from(i + 3))?;
    require_return(body, lane.pending, witness.pending)
}

fn require_park_inventory(
    body: &Body,
    witness: &Evidence,
    has_tail: bool,
) -> Result<(), &'static str> {
    let mut expected = witness
        .program
        .stages
        .iter()
        .map(|stage| stage.capture.local)
        .chain(
            witness
                .program
                .tail_capture
                .filter(|_| has_tail)
                .map(|capture| capture.local),
        );
    let entry = body
        .blocks
        .first()
        .ok_or("missing capture projection entry")?;
    let mut projected = false;
    let field = witness.program.capture_field;
    for (at, statement) in body.statements.iter().enumerate() {
        match statement.action {
            // This is the frame slot address, not the contents of the slot.
            // A block-local redefinition could shadow the entry address on
            // another path in native lowering.
            Action::Project(actual) if actual == field => {
                if projected || !(entry.start as usize..entry.end as usize).contains(&at) {
                    return Err("compiler cleanup capture address is not established in its entry");
                }
                projected = true;
            }
            Action::FutureSave { projection, source } if projection == field => {
                if expected.next() != Some(source) {
                    return Err("compiler cleanup changed an exact capture return");
                }
            }
            _ => {}
        }
    }
    if !projected || expected.next().is_some() {
        return Err("compiler cleanup omitted its capture address or return");
    }
    Ok(())
}

fn require_capture(
    types: &Store,
    body: &Body,
    witness: &Evidence,
    capture: Capture,
) -> Result<(), &'static str> {
    let saved = super::super::framing::transfer(types, body, capture.field, capture.local)?;
    if witness.program.capture_field != capture.field
        || !matches!(saved.kind, ProjectionKind::FutureField(1))
    {
        return Err("compiler cleanup lost its actual dropee capture coordinate");
    }
    Ok(())
}

fn require_sync_calls(
    body: &Body,
    block: BlockId,
    steps: &[SyncStep],
    constructor: Option<Call>,
) -> Result<(), &'static str> {
    let block = body
        .blocks
        .get(block.0 as usize)
        .ok_or("compiler cleanup lost its ordered call block")?;
    let mut actual = body.statements(block).iter().filter_map(|statement| {
        let Action::Evaluate(id) = statement.action else {
            return None;
        };
        body.values
            .get(id.0 as usize)
            .is_some_and(|value| matches!(value.kind, Rvalue::Call { .. }))
            .then_some(id)
    });
    for call in steps.iter().map(|step| step.call).chain(constructor) {
        if !actual
            .next()
            .is_some_and(|value| requires_call(body, value, call))
        {
            return Err("compiler cleanup changed its checked method and field order");
        }
    }
    if actual.next().is_some() {
        return Err("compiler cleanup added an unordered destruction call");
    }
    Ok(())
}

fn require_state_test(
    body: &Body,
    id: ValueId,
    state: ValueId,
    expected: u128,
) -> Result<(), &'static str> {
    let matched = body.values.get(id.0 as usize).is_some_and(|value| {
        value.ty == BOOL
            && matches!(value.kind, Rvalue::Binary {
            operands: BinaryOperands::Neither,
            operator: Punctuation::EqualEqual,
            left,
            right,
        } if left == state && body.values.get(right.0 as usize)
            .is_some_and(|tag| code(body, tag.kind) == Some(expected)))
    });
    if !matched {
        return Err("compiler cleanup changed the tested suspension state");
    }
    Ok(())
}

fn require_state_write(body: &Body, block: BlockId, expected: u128) -> Result<(), &'static str> {
    let block = body
        .blocks
        .get(block.0 as usize)
        .ok_or("compiler cleanup lost its state transition")?;
    let mut writes = body
        .statements(block)
        .iter()
        .filter_map(|statement| match statement.action {
            Action::Store {
                place: Place::Projection(super::STATE),
                value,
            } => Some(value),
            _ => None,
        });
    if !writes.next().is_some_and(|value| {
        body.values
            .get(value.0 as usize)
            .is_some_and(|tag| code(body, tag.kind) == Some(expected))
    }) || writes.next().is_some()
    {
        return Err("compiler cleanup changed its exact persisted suspension state");
    }
    Ok(())
}

fn code(body: &Body, value: Rvalue) -> Option<u128> {
    let Rvalue::Scalar(id) = value else {
        return None;
    };
    let crate::sema::model::Scalar::Integer(value) = body.scalars.get(id.0 as usize)? else {
        return None;
    };
    Some(*value)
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
