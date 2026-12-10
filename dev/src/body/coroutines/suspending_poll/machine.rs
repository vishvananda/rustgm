//! Split the authored CFG at each checked suspension and keep its original edges.
mod await_source;
pub(crate) use await_source::suspended_borrow_roots;
mod partial_storage;
use super::{
    AwaitPoint, BOOL, CONTEXT, Constructed, Emit, FRAME, GraphEvidence, Identity, Permit,
    SiteEvidence, Suspension, checked_application, context_signature, entry_owner, finish_poll,
    index, inner_poll, prelude, resumption,
};
use crate::body::coroutines::PinnedLocal;
use crate::support::hash::{HashMap, HashSet};
use crate::{
    body::{
        drops::values::{Release, generated_birth, return_delivery},
        instantiate::Materialized,
        ir::{
            Action, Block, BlockId, Body, FrameFlagSlot, Local, LocalId, LocalKind, Owner, Place,
            Projection, ProjectionId, ProjectionKind, Rvalue, Statement, Terminator, Value,
            ValueId, VariantId,
        },
        scopes,
        storage::Exit,
    },
    sema::{
        compiler_items::FutureGuards,
        coroutine_methods::Entry,
        members::{FieldId, Selection},
        model::Declarations,
    },
    types::{Kind, Store, TypeId},
};
use await_source::ReturnPhase;
pub(super) use partial_storage::Plan as PartialPlan;
use partial_storage::SavedHole;

struct Stage {
    evidence: SiteEvidence,
    saved: Vec<Slot>,
    result: LocalId,
}

struct Slot {
    source: LocalId,
    projection: ProjectionId,
    holes: Box<[SavedHole]>,
    owned: bool,
    pinned: bool,
}

const RESUME: u32 = 1;
const POLL: u32 = 2;
const READY: u32 = 3;
const PENDING: u32 = 4;
const CONTINUE: u32 = 5;
const AFTER_READY_DROP: u32 = 5;
const UNWIND_PENDING: u32 = 6;
const UNWIND_POLL: u32 = 7;
const UNWIND_SCOPES: u32 = 8;
const ABORT_CLEANUP: u32 = 9;
const UNWIND_CONTINUE: u32 = 10;

fn require_block_capacity(sites: u32, blocks: u32, steps: u32) -> Result<(), &'static str> {
    sites
        .checked_mul(steps)
        .and_then(|n| n.checked_add(sites))
        .and_then(|n| n.checked_add(blocks))
        .and_then(|n| n.checked_add(5))
        .ok_or("too many generated poll blocks")?;
    Ok(())
}

#[derive(Clone, Copy)]
struct Graph<'a> {
    sites: &'a [SiteEvidence],
    pinned: &'a [PinnedLocal],
    count: u32,
    blocks: u32,
    captures: u32,
    steps: u32,
}
impl<'a> Graph<'a> {
    fn checked(evidence: &'a GraphEvidence) -> Result<Self, &'static str> {
        let sites = evidence.sites.as_ref();
        let unwinds = sites
            .first()
            .is_some_and(|site| site.suspension.cleanup.is_some());
        let graph = Self {
            sites,
            pinned: &evidence.pinned,
            count: index(sites.len())?,
            blocks: evidence.blocks,
            captures: evidence.captures,
            steps: if unwinds { UNWIND_CONTINUE } else { CONTINUE },
        };
        require_block_capacity(graph.count, graph.blocks, graph.steps)?;
        if graph.blocks == 0
            || (0..).zip(sites).any(|(ordinal, site)| {
                let suspension = site.suspension;
                suspension.cleanup.is_some() != unwinds
                    || suspension.source_block.0 >= graph.blocks
                    || site.entry != graph.cut(suspension.source_block, ordinal)
                    || site.source_start > suspension.source_end
                    || site.spill_end <= site.child.0
            })
            || !sites.windows(2).all(|pair| {
                let left = pair[0].suspension;
                let right = pair[1].suspension;
                (left.source_block.0, left.source_end) < (right.source_block.0, right.source_end)
                    && pair[0].spill_end <= pair[1].child.0
            })
        {
            return Err("suspending poll changed its authored intervals");
        }
        Ok(graph)
    }

    fn entry(self) -> BlockId {
        BlockId(self.count + 1)
    }

    fn cut(self, block: BlockId, preceding_sites: u32) -> BlockId {
        BlockId(self.entry().0 + 1 + block.0 + self.steps * preceding_sites)
    }

    fn authored(self, original: BlockId) -> Result<BlockId, &'static str> {
        if original.0 >= self.blocks {
            return Err("suspending poll lost an authored branch target");
        }
        let earlier = self
            .sites
            .partition_point(|site| site.suspension.source_block.0 < original.0);
        Ok(self.cut(original, index(earlier)?))
    }

    fn invalid(self) -> BlockId {
        self.cut(BlockId(self.blocks), self.count)
    }

    fn after_dormant_test(self) -> BlockId {
        if self.count == 0 {
            self.invalid()
        } else {
            BlockId(1)
        }
    }
}

impl SiteEvidence {
    fn phase(self, offset: u32) -> BlockId {
        let offset = if self.suspension.cleanup.is_some() {
            match offset {
                READY => READY + 1,
                PENDING => UNWIND_PENDING,
                CONTINUE => UNWIND_CONTINUE,
                _ => offset,
            }
        } else {
            offset
        };
        self.lane(offset)
    }

    fn lane(self, offset: u32) -> BlockId {
        BlockId(self.entry.0 + offset)
    }

    fn ready_result(self) -> BlockId {
        if self.suspension.cleanup.is_some() {
            self.lane(AFTER_READY_DROP)
        } else {
            self.phase(READY)
        }
    }

    fn exceptional(self) -> Option<BlockId> {
        self.suspension.cleanup.map(|_| self.lane(UNWIND_POLL))
    }

    fn inspect(self) -> BlockId {
        let phase = if self.suspension.cleanup.is_some() {
            READY
        } else {
            POLL
        };
        BlockId(self.entry.0 + phase)
    }

    fn unwind_poll(self) -> Terminator {
        Terminator::Unwind {
            normal: self.inspect(),
            cleanup: self.lane(UNWIND_POLL),
        }
    }
}

pub(crate) fn build(
    facts: &mut Declarations,
    application: Materialized,
    entry: &Entry,
    (points, pinned): (&[AwaitPoint], &[LocalId]),
    guards: FutureGuards,
) -> Result<Constructed, &'static str> {
    let (mut body, contract, origin, captures) = checked_application(facts, application, entry)?;
    let count = index(points.len())?;
    if facts.types.has_suspension_frame(entry.method.key().future) != (count != 0) {
        return Err("generated poll requires storage for its actual suspension count");
    }
    require_block_capacity(count, index(body.blocks.len())?, UNWIND_CONTINUE)?;
    prepay(facts, &body, points)?;
    let output = body.result;
    let suspensions = await_source::sites(&body, points, captures, entry.ready)?;
    resumption::frame(&facts.types, &mut body, entry, captures)?;
    entry_owner(&mut body, entry);
    facts
        .aggregates
        .prepare(&mut facts.types, body.locals[0].ty)?;
    facts.aggregates.prepare(&mut facts.types, entry.result)?;
    resumption::cleanup_free_protocol(facts, &body, output)?;
    let context = add_context(&facts.types, &mut body)?;
    let pinned = permanent_slots(facts, &mut body, captures, points, pinned)?;
    let stages = prepare_stages(facts, &mut body, captures, &suspensions, (points, &pinned))?;
    let source = await_source::Original::take(&mut body, captures)?;
    let evidence = GraphEvidence {
        sites: stages.iter().map(|stage| stage.evidence).collect(),
        partial: PartialPlan::new(&stages),
        blocks: index(source.blocks.len())?,
        captures,
        frame: entry.frame,
        repeat_ready: facts
            .types
            .compiler_cleanup_frame(entry.method.key().future)
            .map(|_| entry.ready),
        pinned,
    };
    let flow = Flow {
        graph: Graph::checked(&evidence)?,
        context,
        guards,
        repeat_ready: evidence.repeat_ready,
    };
    generate(facts, &mut body, entry, &source, &stages, &flow)?;
    source.require_relocated(&body)?;
    finish_poll(
        facts,
        body,
        contract,
        entry,
        origin,
        Identity::SuspendingPoll {
            instance: entry.method.instance(),
            evidence: Box::new(evidence),
            guards,
        },
    )
}

fn permanent_slots(
    facts: &Declarations,
    body: &mut Body,
    captures: u32,
    points: &[AwaitPoint],
    pinned: &[LocalId],
) -> Result<Box<[PinnedLocal]>, &'static str> {
    if pinned.is_empty() {
        return Ok(Box::default());
    }
    facts.charge_caller_inputs(
        points.len().saturating_add(pinned.len()),
        pinned
            .len()
            .saturating_mul(size_of::<PinnedLocal>() + size_of::<Projection>()),
    )?;
    let mut field = captures + 1;
    for point in points {
        field = field
            .checked_add(index(
                point.movable_frame_values(pinned).count() + point.flag_count(),
            )?)
            .ok_or("future pinned storage coordinate overflow")?;
    }
    pinned
        .iter()
        .map(|source| {
            let local = LocalId(source.0 + 2);
            let ty = body
                .place_type(Place::Local(local))
                .ok_or("pinned frame lost its actual authored local")?;
            Ok(PinnedLocal {
                local,
                field: frame_field(&facts.types, body, &mut field, ty)?,
            })
        })
        .collect()
}

fn prepay(facts: &Declarations, body: &Body, points: &[AwaitPoint]) -> Result<(), &'static str> {
    use crate::support::retained::Growth;
    let sites = points.len();
    let saved = points.iter().fold(0_usize, |sum, point| {
        sum.saturating_add(point.spill_count())
    });
    let statements = body.statements.len();
    let blocks = body.blocks.len();
    let (holes, mut growth) = partial_storage::growth(points);
    growth.include(Growth::vector::<GraphEvidence>(0, 0, 1));
    let flags = points.iter().map(AwaitPoint::flag_count).sum::<usize>();
    growth.include(Growth::vector::<Local>(
        body.locals.len(),
        body.locals.capacity(),
        sites + 2,
    ));
    growth.include(Growth::vector::<Projection>(
        body.projections.len(),
        body.projections.capacity(),
        body.locals.len() + 4 + 2 * sites + saved + flags,
    ));
    growth.include(Growth::vector::<Value>(
        body.values.len(),
        body.values.capacity(),
        6 + sites * 20 + saved + blocks,
    ));
    growth.include(Growth::vector::<Statement>(
        0,
        0,
        (14 + statements + sites * 48 + 4 * saved + 2 * body.locals.len() + 3 * blocks)
            .saturating_add(2 * holes + flags),
    ));
    growth.include(Growth::vector::<crate::body::ir::Block>(
        0,
        0,
        sites * UNWIND_CONTINUE as usize + 3 + blocks,
    ));
    growth.include(Growth::vector::<ValueId>(
        body.arguments.len(),
        body.arguments.capacity(),
        sites * 3 + blocks,
    ));
    growth.include(Growth::vector::<crate::sema::model::Scalar>(
        body.scalars.len(),
        body.scalars.capacity(),
        sites + 4,
    ));
    growth.include(Growth::vector::<Suspension>(0, 0, sites));
    growth.include(Growth::vector::<Stage>(0, 0, sites));
    growth.include(Growth::vector::<Slot>(0, 0, saved));
    growth.include(Growth::vector::<SiteEvidence>(0, 0, sites));
    growth.include(Growth::vector::<ValueId>(0, 0, sites));
    growth.include(Growth::vector::<LocalId>(
        0,
        0,
        body.locals.len() * 2 + blocks,
    ));
    growth.include(Growth::vector::<await_source::BlockStorage>(0, 0, blocks));
    let exits = body
        .storage
        .as_ref()
        .map_or(0, |storage| storage.exits.len());
    growth.include(Growth::vector::<(usize, Exit)>(0, 0, exits));
    growth.include(Growth::vector::<(usize, crate::body::ir::Temporary)>(
        0,
        0,
        body.temporaries.len(),
    ));
    growth.include(Growth::vector::<Exit>(0, 0, exits + sites + blocks));
    if let Some(owned) = &body.owned {
        growth.include(Growth::vector::<(usize, crate::body::ir::Temporary)>(
            0,
            0,
            owned.created.len(),
        ));
        growth.include(Growth::map::<BlockId, (Release, BlockId)>(
            0,
            0,
            owned.returned.len(),
        ));
        growth.include(Growth::map::<BlockId, Release>(0, 0, owned.returned.len()));
        growth.include(Growth::map::<BlockId, ValueId>(0, 0, owned.returned.len()));
        growth.include(Growth::vector::<crate::body::ir::Temporary>(
            owned.created.len(),
            owned.created.capacity(),
            sites + saved,
        ));
        growth.include(Growth::map::<ValueId, usize>(0, 0, sites));
    }
    let observations = statements
        .saturating_mul(6)
        .saturating_add((body.values.len() + body.projections.len()) * 2)
        .saturating_add(body.temporaries.len() * 2)
        .saturating_add((body.guards.len() + body.guard_places.len()) * 2)
        .saturating_add(body.locals.len() * sites);
    facts.charge_caller_inputs(
        growth.work.saturating_add(observations).saturating_add(512),
        growth.bytes.saturating_add(size_of::<Constructed>()),
    )
}

pub(super) fn add_context(types: &Store, body: &mut Body) -> Result<ProjectionId, &'static str> {
    let Some(Kind::Reference {
        region,
        mutable: true,
        referent,
    }) = types.kind(body.locals[CONTEXT.0 as usize].ty)
    else {
        return Err("suspending poll lost its actual Context receiver");
    };
    let id = ProjectionId(index(body.projections.len())?);
    body.projections.push(Projection {
        base: Place::Local(CONTEXT),
        kind: ProjectionKind::Dereference {
            region,
            mutable: true,
        },
        ty: referent,
    });
    Ok(id)
}

fn prepare_stages(
    facts: &mut Declarations,
    body: &mut Body,
    captures: u32,
    suspensions: &[Suspension],
    (points, pinned): (&[AwaitPoint], &[PinnedLocal]),
) -> Result<Vec<Stage>, &'static str> {
    let Some(first) = suspensions.first() else {
        return Ok(Vec::new());
    };
    let mut field = captures + 1;
    let mut stages: Vec<Stage> = Vec::with_capacity(points.len());
    let count = index(points.len())?;
    let steps = if first.cleanup.is_some() {
        UNWIND_CONTINUE
    } else {
        CONTINUE
    };
    let mut live = vec![0; body.locals.len()];
    let mut child_cleanup = child_cleanup(facts, body);
    for (ordinal, (mut suspension, point)) in (0..).zip(suspensions.iter().copied().zip(points)) {
        suspension.signature = context_signature(
            facts,
            suspension.signature,
            body.locals[CONTEXT.0 as usize].ty,
        )?;
        let ty = body.values[suspension.converted.0 as usize].ty;
        let child = frame_field(&facts.types, body, &mut field, ty)?;
        let cleanup_child = owned_slot(facts, child_cleanup.as_mut(), ty)?;
        let known = ordinal + 1;
        if point.spill_count() != 0
            && let Some((first, last)) = suspension.storage
        {
            for local in body.storage_range(LocalId(first.0 + 2), LocalId(last.0 + 2)) {
                live[local?.0 as usize] = known;
            }
        }
        let mut saved = prepare_slots(
            facts,
            body,
            point,
            &live,
            (known, captures + 3),
            (pinned, &mut field),
            child_cleanup.as_mut(),
        )?;
        for slot in &mut saved {
            for hole in &mut slot.holes {
                if hole.vacancy.kind == crate::body::ir::FrameVacancyKind::MaybeShallow {
                    // With no frame cleanup the vacancy is proof-only. Preserve the
                    // sealed coordinate without emitting a runtime flag transfer.
                    if child_cleanup.is_some() {
                        hole.flag = Some(FrameFlagSlot::new(frame_field(
                            &facts.types,
                            body,
                            &mut field,
                            BOOL,
                        )?)?);
                    } else {
                        field += 1;
                    }
                }
            }
        }
        let result = result_local(facts, body, suspension)?;
        let source_start = stages
            .last()
            .filter(|previous| previous.evidence.suspension.source_block == suspension.source_block)
            .map_or(
                body.blocks[suspension.source_block.0 as usize].start,
                |previous| previous.evidence.suspension.source_end + 2,
            );
        let owned_result = body
            .owned
            .as_ref()
            .is_some_and(|owned| owned.creation(suspension.awaited).is_some());
        stages.push(Stage {
            evidence: SiteEvidence {
                suspension,
                source_start: source_start.max(captures),
                entry: BlockId(count + 2 + suspension.source_block.0 + steps * ordinal),
                child,
                spill_end: index(body.projections.len())?,
                cleanup_child,
                owned_result,
            },
            saved,
            result,
        });
    }
    if let Some(needed) = child_cleanup {
        facts.charge_caller_inputs(needed.steps, 0)?;
    }
    Ok(stages)
}

fn child_cleanup(
    facts: &Declarations,
    body: &Body,
) -> Option<crate::types::destruction::NeedsDrop> {
    let Owner::FutureEntry { key, .. } = body.owner else {
        return None;
    };
    facts.types.has_state_cleanup(key.future).then(|| {
        crate::types::destruction::NeedsDrop::sparse_ordinary(
            facts
                .destructors
                .implementations()
                .iter()
                .map(|drop| drop.item),
        )
    })
}

fn owned_slot(
    facts: &Declarations,
    needs: Option<&mut crate::types::destruction::NeedsDrop>,
    ty: TypeId,
) -> Result<bool, &'static str> {
    let Some(needs) = needs else { return Ok(false) };
    if needs.settle_cleanup_free_child(&facts.types, &facts.aggregates, ty)? {
        return Ok(false);
    }
    needs.demand(&facts.types, &facts.aggregates, ty)
}

fn frame_field(
    types: &Store,
    body: &mut Body,
    next: &mut u32,
    ty: TypeId,
) -> Result<ProjectionId, &'static str> {
    let projection = Projection {
        base: Place::Projection(FRAME),
        kind: ProjectionKind::FutureField(*next),
        ty,
    };
    super::super::framing::field(types, body, &projection)?;
    let id = ProjectionId(index(body.projections.len())?);
    body.projections.push(projection);
    *next += 1;
    Ok(id)
}

fn prepare_slots(
    facts: &Declarations,
    body: &mut Body,
    point: &AwaitPoint,
    live: &[u32],
    (known, offset): (u32, u32),
    (pinned, field): (&[PinnedLocal], &mut u32),
    mut cleanup: Option<&mut crate::types::destruction::NeedsDrop>,
) -> Result<Vec<Slot>, &'static str> {
    point
        .spill_values()
        .map(|place| {
            let Place::Local(local) = place else {
                return Err("suspending poll requires saved local storage");
            };
            if live.get((local.0 + 2) as usize) != Some(&known) {
                return Err("suspending poll changed a saved local's actual lifetime");
            }
            let ty = body.locals[(local.0 + 2) as usize].ty;
            let source = LocalId(local.0 + 2);
            let stable = pinned
                .binary_search_by_key(&source.0, |pinned| pinned.local.0)
                .ok()
                .map(|index| pinned[index].field);
            let holes = partial_storage::holes(point, body, local, offset)?;
            if stable.is_some() && !holes.is_empty() {
                return Err("pinned local requires its complete initialized backing");
            }
            Ok(Slot {
                source,
                projection: if let Some(stable) = stable {
                    stable
                } else {
                    frame_field(&facts.types, body, field, ty)?
                },
                holes,
                owned: owned_slot(facts, cleanup.as_deref_mut(), ty)?,
                pinned: stable.is_some(),
            })
        })
        .collect()
}

fn result_local(
    facts: &mut Declarations,
    body: &mut Body,
    suspension: Suspension,
) -> Result<LocalId, &'static str> {
    let Some(Kind::Function { result: ty, .. }) = facts.types.kind(suspension.signature) else {
        return Err("suspending poll lost its selected child signature");
    };
    facts.aggregates.prepare(&mut facts.types, ty)?;
    let result = LocalId(index(body.locals.len())?);
    body.locals.push(Local {
        scope: scopes::Id(0),
        storage_parent: Some(CONTEXT),
        ty,
        kind: LocalKind::Binding,
        definition: None,
        mutable: false,
        source: body.root_site(),
    });
    Ok(result)
}

struct Flow<'a> {
    graph: Graph<'a>,
    context: ProjectionId,
    guards: FutureGuards,
    repeat_ready: Option<VariantId>,
}

struct StateValues {
    running: ValueId,
    returned: ValueId,
    pending: Vec<ValueId>,
}

fn generate(
    facts: &mut Declarations,
    body: &mut Body,
    entry: &Entry,
    source: &await_source::Original,
    stages: &[Stage],
    flow: &Flow<'_>,
) -> Result<(), &'static str> {
    let owned_result = crate::body::drops::values::needs_output(facts, body.result)?;
    let mut emit = Emit {
        body,
        start: 0,
        owned_result,
    };
    let (state, codes) = dispatch(&mut emit, flow, stages)?;
    let graph = flow.graph;
    emit.state(codes.running);
    for ordinal in 0..graph.captures {
        let target = LocalId(ordinal + 2);
        let projection = ProjectionId(ordinal + 3);
        emit.statement(Action::StorageLive(target));
        emit.statement(Action::Project(projection));
        emit.statement(Action::FutureTake { projection, target });
    }
    emit.block(Terminator::Jump(graph.authored(BlockId(0))?))?;
    authored(facts, &mut emit, entry, source, flow, &codes, stages)?;
    super::super::invalid_poll::append_with_ready(
        facts,
        emit.body,
        state,
        codes.returned,
        flow.guards,
        flow.repeat_ready,
    )
}

fn dispatch(
    emit: &mut Emit<'_>,
    flow: &Flow<'_>,
    stages: &[Stage],
) -> Result<(ValueId, StateValues), &'static str> {
    let graph = flow.graph;
    let [state, dormant, running, returned, first_pending] = prelude(emit)?;
    emit.statement(Action::Project(flow.context));
    for pinned in graph.pinned {
        emit.statement(Action::Project(pinned.field));
    }
    for stage in stages {
        emit.statement(Action::Project(stage.evidence.child));
        for slot in &stage.saved {
            if !slot.pinned {
                emit.statement(Action::Project(slot.projection));
            }
            for flag in slot.holes.iter().filter_map(|hole| hole.flag) {
                emit.statement(Action::Project(flag.projection()));
            }
        }
    }
    let mut pending = Vec::with_capacity(stages.len());
    if graph.count != 0 {
        pending.push(first_pending);
    }
    for ordinal in 1..graph.count {
        pending.push(emit.number(u128::from(ordinal + 3))?);
    }
    let first = emit.is(state, dormant)?;
    emit.block(Terminator::Branch {
        condition: first,
        yes: graph.entry(),
        no: graph.after_dormant_test(),
    })?;
    for ((ordinal, site), &pending) in (0..graph.count).zip(graph.sites).zip(&pending) {
        let condition = emit.is(state, pending)?;
        emit.block(Terminator::Branch {
            condition,
            yes: site.phase(RESUME),
            no: if ordinal + 1 == graph.count {
                graph.invalid()
            } else {
                BlockId(ordinal + 2)
            },
        })?;
    }
    Ok((
        state,
        StateValues {
            running,
            returned,
            pending,
        },
    ))
}

fn authored(
    facts: &mut Declarations,
    emit: &mut Emit<'_>,
    entry: &Entry,
    source: &await_source::Original,
    flow: &Flow<'_>,
    codes: &StateValues,
    stages: &[Stage],
) -> Result<(), &'static str> {
    let mut deliveries = HashMap::default();
    let mut stages = stages.iter().zip(&codes.pending).peekable();
    for (ordinal, block) in (0..).zip(&source.blocks) {
        let original = BlockId(ordinal);
        let mut start = block.start.max(flow.graph.captures);
        let mut moved_cleanup = None;
        while stages
            .peek()
            .is_some_and(|(stage, _)| stage.evidence.suspension.source_block == original)
        {
            let (stage, &pending) = stages.next().ok_or("suspending poll lost its stage")?;
            generate_stage(
                facts,
                emit,
                entry,
                source,
                stage,
                flow,
                [codes.running, pending],
            )?;
            start = stage.evidence.suspension.source_end + 2;
            moved_cleanup = stage.evidence.suspension.cleanup;
        }
        let segment_start = start;
        let (prepared, phase) =
            prepare_completion(emit, entry, source, original, &mut start, codes.returned)?;
        let inserted = if let Some(prepared) = prepared
            && prepared.destination != original
        {
            if deliveries
                .insert(prepared.destination, prepared.output)
                .is_some()
            {
                return Err("async cleanup has conflicting normal delivery paths");
            }
            Some(start)
        } else {
            None
        };
        source.append(emit, original, start..block.end, phase)?;
        source.endpoints(emit, original, block, phase, |target| {
            if moved_cleanup == Some(target) {
                return Ok(None);
            }
            flow.graph.authored(target).map(Some)
        })?;
        let terminator = await_source::after_await(block.terminator, moved_cleanup)?;
        let terminator = await_source::terminator(
            terminator,
            (segment_start, emit.start),
            inserted,
            |target| flow.graph.authored(target),
        )?;
        let completed = if let Some(output) = deliveries.remove(&original) {
            emit.state(codes.returned);
            Some(output)
        } else {
            prepared
                .filter(|row| row.destination == original)
                .map(|row| row.output)
        };
        emit_end(emit, entry, block, terminator, codes.returned, completed)?;
    }
    if !deliveries.is_empty() {
        return Err("async cleanup lost the normal delivery of an owned result");
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct PreparedReturn {
    output: ValueId,
    destination: BlockId,
}

fn prepare_completion(
    emit: &mut Emit<'_>,
    entry: &Entry,
    source: &await_source::Original,
    block: BlockId,
    cursor: &mut u32,
    returned: ValueId,
) -> Result<(Option<PreparedReturn>, ReturnPhase), &'static str> {
    let Some(&(release, destination)) = source.returns.get(&block) else {
        return Ok((None, ReturnPhase::Unsplit));
    };
    let crate::body::storage::Location::At { before, .. } = release.location else {
        return Err("async poll lost its authored result transfer point");
    };
    if !emit.owned_result || before < *cursor {
        return Err("async poll cannot transfer the actual owned result");
    }
    source.append(emit, block, *cursor..before, ReturnPhase::Unsplit)?;
    source.relocate(
        emit,
        block,
        before..before + 1,
        ReturnPhase::Before(release),
    )?;
    let output = poll_result(emit, entry, Some(release.value), Some(release.exits_before))?;
    if block == destination {
        emit.state(returned);
    }
    *cursor = before;
    Ok((
        Some(PreparedReturn {
            output,
            destination,
        }),
        ReturnPhase::After(release),
    ))
}

fn poll_result(
    emit: &mut Emit<'_>,
    entry: &Entry,
    payload: Option<ValueId>,
    release: Option<u32>,
) -> Result<ValueId, &'static str> {
    let fields = emit.arguments(payload.as_slice())?;
    let output = emit.value(
        entry.result,
        Rvalue::Aggregate {
            variant: Some(if payload.is_some() {
                entry.ready
            } else {
                entry.pending
            }),
            fields,
        },
    )?;
    if emit.owned_result {
        crate::body::drops::values::return_output(emit.body, output, release)?;
    }
    Ok(output)
}

fn emit_end(
    emit: &mut Emit<'_>,
    entry: &Entry,
    block: &Block,
    terminator: Terminator,
    returned: ValueId,
    prepared: Option<ValueId>,
) -> Result<(), &'static str> {
    if let Terminator::Return(completion) = terminator {
        let output = if let Some(prepared) = prepared {
            prepared
        } else {
            let output = poll_result(emit, entry, Some(completion), None)?;
            emit.state(returned);
            output
        };
        finish(emit, output)?;
    } else {
        emit.block(terminator)?;
    }
    let generated = emit
        .body
        .blocks
        .last_mut()
        .ok_or("suspending poll lost its source ending")?;
    generated.source = block.source;
    Ok(())
}

fn generate_stage(
    facts: &mut Declarations,
    emit: &mut Emit<'_>,
    entry: &Entry,
    source: &await_source::Original,
    stage: &Stage,
    flow: &Flow<'_>,
    [running, pending]: [ValueId; 2],
) -> Result<(), &'static str> {
    let evidence = stage.evidence;
    let suspension = evidence.suspension;
    let original = suspension.source_block;
    source.append(
        emit,
        original,
        evidence.source_start..suspension.source_end,
        ReturnPhase::Unsplit,
    )?;
    source.relocate(
        emit,
        original,
        suspension.source_end..suspension.source_end + 1,
        ReturnPhase::Unsplit,
    )?;
    begin_child(emit, stage)?;
    emit.block(Terminator::Jump(evidence.phase(POLL)))?;
    emit.state(running);
    emit.block(Terminator::Jump(evidence.phase(POLL)))?;
    let polled = inner_poll(facts, emit, suspension, evidence.child, flow.context)?;
    if suspension.cleanup.is_some() {
        emit.block(evidence.unwind_poll())?;
    }
    if evidence.owned_result {
        // Pending owns no payload, and Ready relinquishes its payload on the ready edge.
        generated_birth(emit.body, polled, None)?;
    }
    emit.statement(Action::StorageLive(stage.result));
    emit.statement(Action::Store {
        place: Place::Local(stage.result),
        value: polled,
    });
    let ready = emit.value(
        BOOL,
        Rvalue::IsVariant {
            place: Place::Local(stage.result),
            variant: suspension.ready,
        },
    )?;
    emit.block(Terminator::Branch {
        condition: ready,
        yes: evidence.phase(READY),
        no: evidence.phase(PENDING),
    })?;
    ready_child(facts, emit, source, stage)?;
    emit.statement(Action::StorageDead(stage.result));
    emit.state(pending);
    let output = poll_result(emit, entry, None, None)?;
    finish(emit, output)?;
    if let Some(cleanup) = suspension.cleanup {
        cleanup_child(emit, source, stage, flow, cleanup)?;
    }
    Ok(())
}

fn begin_child(emit: &mut Emit<'_>, stage: &Stage) -> Result<(), &'static str> {
    let suspension = stage.evidence.suspension;
    emit.statement(Action::Store {
        place: Place::Projection(stage.evidence.child),
        value: suspension.converted,
    });
    for slot in &stage.saved {
        let local = slot.source;
        if slot.pinned {
            // End stack ownership without accessing the aliased frame bytes.
            emit.statement(Action::FutureAnchor {
                projection: slot.projection,
                source: local,
            });
            continue;
        }
        if !slot.holes.is_empty() {
            for hole in &slot.holes {
                if let Some(flag) = hole.flag {
                    emit.statement(Action::FutureFlag {
                        projection: hole.vacancy.projection,
                        flag: flag.projection(),
                    });
                }
            }
            emit.statement(Action::FutureSave {
                projection: slot.projection,
                source: local,
            });
            continue;
        }
        let ty = emit.body.locals[local.0 as usize].ty;
        let value = emit.value(ty, Rvalue::Read(Place::Local(local)))?;
        if slot.owned {
            generated_birth(emit.body, value, None)?;
        }
        emit.statement(Action::Store {
            place: Place::Projection(slot.projection),
            value,
        });
    }
    if let Some((first, last)) = suspension.storage {
        emit.statement(Action::end_storage(
            LocalId(first.0 + 2),
            LocalId(last.0 + 2),
        ));
    }
    Ok(())
}

fn ready_child(
    facts: &Declarations,
    emit: &mut Emit<'_>,
    source: &await_source::Original,
    stage: &Stage,
) -> Result<(), &'static str> {
    let evidence = stage.evidence;
    let suspension = evidence.suspension;
    restore_saved(emit, stage);
    if evidence.cleanup_child {
        emit.statement(Action::FutureDrop(evidence.child));
    }
    if suspension.cleanup.is_some() {
        let normal = evidence.ready_result();
        let next = if evidence.cleanup_child {
            Terminator::UnwindCleanup {
                normal,
                cleanup: evidence.lane(UNWIND_SCOPES),
                before: index(emit.body.statements.len() - 1)?,
            }
        } else {
            Terminator::Jump(normal)
        };
        emit.block(next)?;
    }
    ready_payload(
        facts,
        emit,
        stage.result,
        suspension.awaited,
        suspension.ready,
    )?;
    let at = suspension.source_end + 1;
    source.append(
        emit,
        suspension.source_block,
        at..at + 1,
        ReturnPhase::Unsplit,
    )?;
    if evidence.owned_result {
        await_source::relocate_await_birth(emit.body, suspension.awaited)?;
    }
    emit.statement(Action::StorageDead(stage.result));
    emit.block(Terminator::Jump(evidence.phase(CONTINUE)))
}

fn restore_saved(emit: &mut Emit<'_>, stage: &Stage) {
    for slot in &stage.saved {
        emit.statement(Action::FutureTake {
            projection: slot.projection,
            target: slot.source,
        });
        for hole in &slot.holes {
            emit.statement(Action::FutureHole {
                projection: hole.vacancy.projection,
                target: slot.source,
                kind: hole.vacancy.kind,
                flag: hole.flag,
            });
        }
    }
}

fn cleanup_child(
    emit: &mut Emit<'_>,
    source: &await_source::Original,
    stage: &Stage,
    flow: &Flow<'_>,
    cleanup: BlockId,
) -> Result<(), &'static str> {
    let evidence = stage.evidence;
    restore_saved(emit, stage);
    let normal = evidence.lane(UNWIND_SCOPES);
    let next = if evidence.cleanup_child {
        emit.statement(Action::FutureDrop(evidence.child));
        Terminator::UnwindCleanup {
            normal,
            cleanup: evidence.lane(ABORT_CLEANUP),
            before: index(emit.body.statements.len() - 1)?,
        }
    } else {
        Terminator::Jump(normal)
    };
    emit.block(next)?;
    source.relocate_edges(emit.body, evidence.suspension.source_block, |target| {
        if target == cleanup {
            flow.graph.authored(target).map(Some)
        } else {
            Ok(None)
        }
    })?;
    emit.block(Terminator::Jump(flow.graph.authored(cleanup)?))?;
    emit.block(Terminator::Panic)
}

fn finish(emit: &mut Emit<'_>, output: ValueId) -> Result<(), &'static str> {
    crate::body::build::finish_factory_through(emit.body, emit.start, output, Some(CONTEXT))?;
    emit.start = index(emit.body.statements.len())?;
    Ok(())
}

pub(in crate::body::coroutines) fn require_original(
    evidence: &GraphEvidence,
    original: &Body,
    body: &Body,
) -> Result<(), &'static str> {
    let graph = Graph::checked(evidence)?;
    if original.blocks.len() != graph.blocks as usize {
        return Err("suspending poll changed its authored block inventory");
    }
    let releases = if body.owned.is_some() {
        await_source::original_returns(original)?
    } else {
        crate::support::hash::HashMap::default()
    };
    // Only an actual await needs a source storage inventory. A generic
    // original can still have ownership bookkeeping removed at specialization.
    let mut inventory = (!graph.sites.is_empty())
        .then(|| await_source::Inventory::new(original))
        .transpose()?;
    let captures = match &inventory {
        Some(inventory) => inventory.captures,
        None => await_source::capture_count(original)?,
    };
    if captures != graph.captures {
        return Err("generated poll changed its authored capture inventory");
    }
    let projection_offset = captures + 3;
    await_source::require_selections(original, body, projection_offset)?;
    await_source::require_guards(original, body, projection_offset)?;
    let mut deliveries = HashSet::default();
    let mut remaining = graph.sites.iter().peekable();
    for (ordinal, block) in (0..).zip(&original.blocks) {
        let source_block = BlockId(ordinal);
        let mut start = block.start.max(graph.captures);
        let mut generated = graph.authored(source_block)?;
        let mut moved_cleanup = None;
        while remaining
            .peek()
            .is_some_and(|site| site.suspension.source_block == source_block)
        {
            let site = remaining
                .next()
                .ok_or("suspending poll lost an authored suspension")?;
            let suspension = site.suspension;
            let at = suspension.source_end + 1;
            let actual = inventory
                .as_mut()
                .ok_or("generated poll lost its authored suspension inventory")?
                .next(source_block, suspension.awaited, at)?;
            if !same_source(actual, suspension)
                || site.source_start != start
                || site.entry != generated
            {
                return Err("generated poll changed one of its checked suspension sites");
            }
            let head = &body.blocks[generated.0 as usize];
            await_source::require_retained(
                body,
                head.start as usize,
                &original.statements[start as usize..suspension.source_end as usize],
                projection_offset,
            )?;
            require_await_result(original, body, *site, at, projection_offset)?;
            start = at + 1;
            generated = site.phase(CONTINUE);
            moved_cleanup = suspension.cleanup;
        }
        let release = releases
            .get(&source_block)
            .map(|&release| checked_release(original, body, generated, graph, release))
            .transpose()?
            .flatten();
        if let Some(release) = release
            && release.delayed
            && !deliveries.insert(release.destination)
        {
            return Err("async poll changed the actual return delivery inventory");
        }
        require_end(
            original,
            body,
            block,
            start,
            &body.blocks[generated.0 as usize],
            graph,
            (moved_cleanup, release, deliveries.remove(&source_block)),
        )?;
    }
    if !deliveries.is_empty() {
        return Err("async poll omitted a checked normal return delivery");
    }
    Ok(())
}

fn require_await_result(
    original: &Body,
    body: &Body,
    site: SiteEvidence,
    at: u32,
    projection_offset: u32,
) -> Result<(), &'static str> {
    let ready = &body.blocks[site.ready_result().0 as usize];
    let restored = body
        .statements(ready)
        .iter()
        .position(|stmt| stmt.action == Action::Evaluate(site.suspension.awaited))
        .ok_or("suspending poll lost its authored await result")?;
    await_source::require_retained(
        body,
        ready.start as usize + restored,
        &original.statements[at as usize..=at as usize],
        projection_offset,
    )?;
    let source = original
        .owned
        .as_ref()
        .and_then(|owned| owned.creation(site.suspension.awaited));
    let actual = body
        .owned
        .as_ref()
        .and_then(|owned| owned.creation(site.suspension.awaited));
    match (site.owned_result, source, actual) {
        // The checked concrete application may specialize a possible
        // generic-owned value to a cleanup-free result.
        (false, _, None) => Ok(()),
        (true, Some(source), Some(actual))
            if actual.lifetime == source.lifetime
                && actual.source == source.source
                && actual.exits_before == source.exits_before
                && actual.block == site.ready_result()
                && actual.before as usize == ready.start as usize + restored + 1 =>
        {
            Ok(())
        }
        _ => Err("suspending poll changed the authored await result's ownership"),
    }
}

#[derive(Clone, Copy)]
struct CheckedRelease {
    before: u32,
    output: ValueId,
    destination: BlockId,
    delayed: bool,
}

fn checked_release(
    original: &Body,
    body: &Body,
    generated: BlockId,
    graph: Graph<'_>,
    release: Release,
) -> Result<Option<CheckedRelease>, &'static str> {
    use crate::body::storage::Location;
    let Location::At { block, before } = release.location else {
        return Err("owned async return lacks its authored statement point");
    };
    let destination = return_delivery(&original.blocks, release)?;
    let delayed = destination != block;
    let delivered = if delayed {
        graph.authored(destination)?
    } else {
        generated
    };
    let Terminator::Return(output) = body.blocks[delivered.0 as usize].terminator else {
        return Err("suspending poll lost its owned Ready delivery");
    };
    Ok(body
        .owned
        .as_ref()
        .filter(|owned| owned.creation(output).is_some())
        .map(|_| CheckedRelease {
            before,
            output,
            destination,
            delayed,
        }))
}

fn require_end(
    original: &Body,
    body: &Body,
    block: &Block,
    start: u32,
    generated: &Block,
    graph: Graph<'_>,
    (moved_cleanup, release, previously_prepared): (Option<BlockId>, Option<CheckedRelease>, bool),
) -> Result<(), &'static str> {
    require_finishing_statements(
        original,
        body,
        block,
        start,
        generated,
        graph.captures + 3,
        release,
    )?;
    let terminator = await_source::after_await(block.terminator, moved_cleanup)?;
    let inserted = release.filter(|row| row.delayed).map(|row| row.before);
    let expected =
        await_source::terminator(terminator, (start, generated.start), inserted, |target| {
            graph.authored(target)
        })?;
    let actual = generated.terminator;
    let retained = block.end - start;
    let valid = match (expected, actual) {
        (Terminator::Return(completion), Terminator::Return(output)) => {
            generated.end - generated.start == retained + if previously_prepared { 2 } else { 3 }
                && matches!(body.values.get(output.0 as usize).map(|value| value.kind),
                    Some(Rvalue::Aggregate { fields, .. })
                    if body.arguments.get(fields.start as usize..fields.end as usize) == Some(&[completion]))
        }
        _ => {
            actual == expected
                && generated.end - generated.start == retained + u32::from(inserted.is_some())
        }
    };
    if !valid || generated.source != block.source {
        return Err("suspending poll changed an authored finishing edge");
    }
    Ok(())
}

fn require_finishing_statements(
    original: &Body,
    body: &Body,
    block: &Block,
    start: u32,
    generated: &Block,
    projection_offset: u32,
    release: Option<CheckedRelease>,
) -> Result<(), &'static str> {
    let original = &original.statements[start as usize..block.end as usize];
    let first = generated.start as usize;
    let Some(release) = release else {
        return await_source::require_retained(body, first, original, projection_offset);
    };
    let before = release.before;
    let length = before
        .checked_sub(start)
        .ok_or("owned async return precedes its active segment")? as usize;
    let (prefix, suffix) = original
        .split_at_checked(length)
        .ok_or("owned async return follows its active segment")?;
    let inserted = first + length;
    let count = if release.delayed { 1 } else { 2 };
    if body
        .statements
        .get(inserted)
        .is_none_or(|stmt| stmt.action != Action::Evaluate(release.output))
        || !release.delayed
            && !matches!(
                body.statements.get(inserted + 1).map(|stmt| stmt.action),
                Some(Action::Store {
                    place: Place::Projection(super::STATE),
                    ..
                })
            )
    {
        return Err("owned async return changed its authored transfer position");
    }
    await_source::require_retained(body, first, prefix, projection_offset)?;
    await_source::require_retained(body, inserted + count, suffix, projection_offset)
}

fn same_source(actual: Suspension, selected: Suspension) -> bool {
    actual.source_block == selected.source_block
        && actual.source_end == selected.source_end
        && actual.storage == selected.storage
        && actual.cleanup == selected.cleanup
        && actual.converted == selected.converted
        && actual.method == selected.method
        && actual.ready == selected.ready
}

pub(in crate::body::coroutines) fn validate(
    types: &Store,
    body: &Body,
    permit: &Permit,
    evidence: &GraphEvidence,
    guards: FutureGuards,
) -> Result<(), &'static str> {
    let graph = Graph::checked(evidence)?;
    if body.source != permit.source
        || body.instance != permit.instance()
        || body.const_context
        || types.has_suspension_frame(permit.future) != (graph.count != 0)
        || (types.compiler_cleanup_frame(permit.future).is_some()
            != evidence.repeat_ready.is_some())
        || body.place_type(Place::Projection(FRAME)) != Some(evidence.frame)
        || !matches!(body.owner, Owner::FutureEntry { key, signature, execution } if
            Some(key) == permit.entry() && signature == permit.public && execution == permit.execution)
        || body.blocks.len() <= graph.invalid().0 as usize
        || body.blocks[graph.entry().0 as usize].terminator
            != Terminator::Jump(graph.authored(BlockId(0))?)
        || !matches!(body.blocks[0].terminator, Terminator::Branch { yes, no, .. }
            if yes == graph.entry() && no == graph.after_dormant_test())
    {
        return Err("suspending poll lost its checked frame, dispatcher or actual entry");
    }
    let mut anchors = 0;
    for (ordinal, site) in (0..graph.count).zip(graph.sites) {
        validate_site(types, body, graph, ordinal, *site)?;
        if !graph.pinned.is_empty() {
            anchors += validate_pinned_transfers(body, *site, graph.pinned)?;
        }
    }
    if anchors
        != body
            .statements
            .iter()
            .filter(|stmt| matches!(stmt.action, Action::FutureAnchor { .. }))
            .count()
    {
        return Err("suspending poll added an unauthenticated pinned release");
    }
    validate_child_cleanup(body, graph.sites)?;
    validate_pinned_storage(types, body, &evidence.pinned)?;
    evidence.partial.validate(body)?;
    let state_type = types.future_state_type(permit.future)?;
    let state = state_input(body, state_type, 5, |kind| {
        matches!(kind, Rvalue::Read(Place::Projection(super::STATE)))
    })?;
    let returned = state_input(body, state_type, 8, |kind| {
        matches!(kind, Rvalue::Scalar(id)
        if matches!(body.scalars.get(id.0 as usize), Some(crate::sema::model::Scalar::Integer(2))))
    })?;
    super::super::invalid_poll::validate_with_ready(
        types,
        body,
        graph.invalid().0,
        state,
        returned,
        guards,
        evidence.repeat_ready,
    )
}

fn validate_pinned_transfers(
    body: &Body,
    site: SiteEvidence,
    pinned: &[PinnedLocal],
) -> Result<usize, &'static str> {
    let begin = &body.blocks[site.entry.0 as usize];
    let released = body.statements(begin).iter().skip_while(|stmt| {
        !matches!(stmt.action, Action::Store { place: Place::Projection(child), .. } if child == site.child)
    }).filter_map(|stmt| match stmt.action {
        Action::FutureAnchor { projection, source } => Some((projection, source)),
        _ => None,
    });
    for id in std::iter::once(site.phase(READY)).chain(site.exceptional()) {
        let block = &body.blocks[id.0 as usize];
        let restored = body.statements(block).iter().filter_map(|stmt| {
            let Action::FutureTake { projection, target } = stmt.action else {
                return None;
            };
            let index = pinned
                .binary_search_by_key(&target.0, |pin| pin.local.0)
                .ok()?;
            (pinned[index].field == projection).then_some((projection, target))
        });
        if !released.clone().eq(restored) {
            return Err("pinned local restore does not match its checked initialized backing");
        }
    }
    Ok(released.count())
}

fn validate_pinned_storage(
    types: &Store,
    body: &Body,
    pinned: &[PinnedLocal],
) -> Result<(), &'static str> {
    if !pinned
        .windows(2)
        .all(|pair| pair[0].local.0 < pair[1].local.0)
    {
        return Err("future pinned locals are not the checked distinct lexical roots");
    }
    for pinned in pinned {
        let field = body
            .projections
            .get(pinned.field.0 as usize)
            .ok_or("future pinned local lost its backing field")?;
        if pinned.local.0 < 2
            || field.base != Place::Projection(FRAME)
            || body.place_type(Place::Local(pinned.local)) != Some(field.ty)
            || super::super::framing::field(types, body, field)? == 0
        {
            return Err("future pinned local changed its actual in-frame storage");
        }
    }
    Ok(())
}

fn validate_child_cleanup(body: &Body, sites: &[SiteEvidence]) -> Result<(), &'static str> {
    let mut count = 0;
    for site in sites {
        let ready = &body.blocks[site.phase(READY).0 as usize];
        let drops = body
            .statements(ready)
            .iter()
            .filter_map(|stmt| match stmt.action {
                Action::FutureDrop(field) => Some(field),
                _ => None,
            });
        if !drops.eq(site.cleanup_child.then_some(site.child)) {
            return Err("future poll changed its actual completed child cleanup");
        }
        count += usize::from(site.cleanup_child);
        if let Some(exceptional) = site.exceptional() {
            let actual = body
                .statements(&body.blocks[exceptional.0 as usize])
                .iter()
                .filter_map(|stmt| match stmt.action {
                    Action::FutureDrop(field) => Some(field),
                    _ => None,
                });
            if !actual.eq(site.cleanup_child.then_some(site.child)) {
                return Err("future poll changed its actual exceptional child cleanup");
            }
            count += usize::from(site.cleanup_child);
        }
    }
    if count
        != body
            .statements
            .iter()
            .filter(|stmt| {
                matches!(
                    stmt.action,
                    Action::FutureDrop(_) | Action::FutureDropIf { .. }
                )
            })
            .count()
    {
        return Err("future poll added unauthenticated frame cleanup");
    }
    Ok(())
}

fn state_input(
    body: &Body,
    state: TypeId,
    at: usize,
    kind: impl FnOnce(Rvalue) -> bool,
) -> Result<ValueId, &'static str> {
    let Some(Action::Evaluate(id)) = body.statements.get(at).map(|stmt| stmt.action) else {
        return Err("suspending poll lost its generated state input");
    };
    if body
        .values
        .get(id.0 as usize)
        .is_none_or(|value| value.ty != state || !kind(value.kind))
    {
        return Err("suspending poll changed its generated state input");
    }
    Ok(id)
}

fn validate_site(
    types: &Store,
    body: &Body,
    graph: Graph<'_>,
    ordinal: u32,
    evidence: SiteEvidence,
) -> Result<(), &'static str> {
    let child = body
        .projections
        .get(evidence.child.0 as usize)
        .ok_or("suspending poll lost its child frame field")?;
    let term = |phase| body.blocks[evidence.phase(phase).0 as usize].terminator;
    let site = evidence.suspension;
    let dispatch_next = if ordinal + 1 == graph.count {
        graph.invalid()
    } else {
        BlockId(ordinal + 2)
    };
    let begin = &body.blocks[evidence.entry.0 as usize];
    let poll = &body.blocks[evidence.phase(POLL).0 as usize];
    if super::super::framing::field(types, body, child)? <= graph.captures
        || !matches!(body.blocks[(ordinal + 1) as usize].terminator, Terminator::Branch { yes, no, .. }
            if yes == evidence.phase(RESUME) && no == dispatch_next)
        || !matches!((begin.terminator, term(RESUME)), (Terminator::Jump(start), Terminator::Jump(resume))
            if start == evidence.phase(POLL) && resume == start)
        || !matches!(body.blocks[evidence.inspect().0 as usize].terminator, Terminator::Branch { yes, no, .. }
            if yes == evidence.phase(READY) && no == evidence.phase(PENDING))
        || !matches!(term(PENDING), Terminator::Return(_))
        || !body.statements(begin).iter().any(|stmt| stmt.action ==
            Action::Store { place: Place::Projection(evidence.child), value: site.converted })
        || !body.statements(poll).iter().any(|stmt| matches!(stmt.action, Action::Evaluate(id)
            if matches!(body.values.get(id.0 as usize).map(|value| value.kind), Some(Rvalue::Call { callee, signature, .. })
                if callee == site.method && signature == site.signature)
            && body.owned.as_ref().is_some_and(|owned| owned.creation(id).is_some())
                == evidence.owned_result))
    {
        return Err("suspending poll changed an authored child or its dispatch");
    }
    if let Some(cleanup) = site.cleanup {
        validate_unwind(body, graph, evidence, cleanup, poll.terminator)?;
    }
    if body.blocks[evidence.ready_result().0 as usize].terminator
        != Terminator::Jump(evidence.phase(CONTINUE))
    {
        return Err("suspending poll changed an authored continuation edge");
    }
    Ok(())
}

fn validate_unwind(
    body: &Body,
    graph: Graph<'_>,
    evidence: SiteEvidence,
    cleanup: BlockId,
    poll: Terminator,
) -> Result<(), &'static str> {
    let block = |id: BlockId| &body.blocks[id.0 as usize];
    let scopes = evidence.lane(UNWIND_SCOPES);
    let abort = evidence.lane(ABORT_CLEANUP);
    let require_drop = |id, normal, cleanup| {
        let actual = block(id);
        actual.terminator
            == if evidence.cleanup_child {
                Terminator::UnwindCleanup {
                    normal,
                    cleanup,
                    before: actual.end - 1,
                }
            } else {
                Terminator::Jump(normal)
            }
    };
    if poll != evidence.unwind_poll()
        || !require_drop(evidence.lane(UNWIND_POLL), scopes, abort)
        || !require_drop(evidence.phase(READY), evidence.ready_result(), scopes)
        || block(scopes).terminator != Terminator::Jump(graph.authored(cleanup)?)
        || block(abort).terminator != Terminator::Panic
    {
        return Err("suspending poll changed its actual exceptional cleanup lanes");
    }
    Ok(())
}

fn ready_payload(
    facts: &Declarations,
    emit: &mut Emit<'_>,
    result: LocalId,
    awaited: ValueId,
    ready: VariantId,
) -> Result<(), &'static str> {
    let field = facts
        .members
        .variants
        .get(ready.0 as usize)
        .ok_or("suspension lost its actual Ready payload")?
        .start;
    let projection = ProjectionId(index(emit.body.projections.len())?);
    let output = &mut emit.body.values[awaited.0 as usize];
    emit.body.projections.push(Projection {
        base: Place::Local(result),
        kind: ProjectionKind::Field(Selection::Nominal(FieldId(field))),
        ty: output.ty,
    });
    output.kind = Rvalue::Read(Place::Projection(projection));
    emit.statement(Action::Project(projection));
    Ok(())
}
