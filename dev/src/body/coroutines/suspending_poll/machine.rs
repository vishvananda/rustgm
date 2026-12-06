//! Poll and continue distinct checked suspension sites in one straight-line body.
mod linear_source;
use super::{
    AwaitPoint, BOOL, CONTEXT, Constructed, Emit, FRAME, Identity, Permit, SiteEvidence,
    Suspension, checked_application, context_signature, entry_owner, finish_poll, index,
    inner_poll, prelude, resumption,
};
use crate::{
    body::{
        instantiate::Materialized,
        ir::{
            Action, BlockId, Body, Local, LocalId, LocalKind, Owner, Place, Projection,
            ProjectionId, ProjectionKind, Rvalue, Statement, Terminator, Value, ValueId,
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
use linear_source as source;

struct Stage {
    evidence: SiteEvidence,
    saved: Vec<Slot>,
    result: LocalId,
}

struct Slot {
    source: LocalId,
    projection: ProjectionId,
}

const ENTER: u32 = 0;
const RESUME: u32 = 1;
const POLL: u32 = 2;
const READY: u32 = 3;
const PENDING: u32 = 4;

#[derive(Clone, Copy)]
struct Graph<'a> {
    sites: &'a [SiteEvidence],
    count: u32,
    last_await: u32,
    suffix: u32,
}
impl<'a> Graph<'a> {
    fn checked(sites: &'a [SiteEvidence]) -> Result<Self, &'static str> {
        let last = sites
            .last()
            .ok_or("suspending poll lost its checked sites")?;
        let count = index(sites.len())?;
        let last_await = last.suspension.source_block.0;
        let suffix = last
            .suspension
            .source_blocks
            .checked_sub(last_await + 1)
            .ok_or("suspending poll lost its authored continuation blocks")?;
        let mut entry = count + 1;
        let mut first = BlockId(0);
        for site in sites {
            if site.entry.0 != entry
                || site.source_first != first
                || site.suspension.source_block.0 < first.0
                || site.suspension.source_blocks != last.suspension.source_blocks
            {
                return Err("suspending poll changed its authored intervals");
            }
            entry += 5 + site.suspension.source_block.0 - first.0;
            first = site.suspension.source_block;
        }
        Ok(Self {
            sites,
            count,
            last_await,
            suffix,
        })
    }

    fn site(self, ordinal: u32, phase: u32) -> BlockId {
        let site = self.sites[ordinal as usize];
        if phase == ENTER {
            return site.entry;
        }
        let suffix = if ordinal + 1 == self.count && phase == PENDING {
            self.suffix
        } else {
            0
        };
        BlockId(self.last_prefix(ordinal).0 + phase + suffix)
    }

    fn invalid(self) -> BlockId {
        BlockId(self.site(self.count - 1, PENDING).0 + 1)
    }

    fn last_prefix(self, ordinal: u32) -> BlockId {
        let site = self.sites[ordinal as usize];
        BlockId(site.entry.0 + (site.suspension.source_block.0 - site.source_first.0))
    }

    fn prefix_map(self, ordinal: u32) -> source::BlockMap {
        let site = self.sites[ordinal as usize];
        source::BlockMap {
            first: site.source_first.0 + 1,
            last: site.suspension.source_block.0,
            destination: site.entry.0 + 1,
        }
    }

    fn suffix_map(self) -> source::BlockMap {
        source::BlockMap {
            first: self.last_await + 1,
            last: self.last_await + self.suffix,
            destination: self.site(self.count - 1, READY).0 + 1,
        }
    }
}

pub(crate) fn build(
    facts: &mut Declarations,
    application: Materialized,
    entry: &Entry,
    points: &[AwaitPoint],
    guards: FutureGuards,
) -> Result<Constructed, &'static str> {
    let (mut body, contract, origin, captures) = checked_application(facts, application, entry)?;
    let limit = u32::from(u8::MAX - 2);
    let count = index(points.len())?;
    if !(1..=limit).contains(&count) {
        return Err("suspending poll requires between one and 253 checked sites");
    }
    prepay(facts, &body, points)?;
    let suspensions = source::sites(&body, points, captures)?;
    resumption::frame(&facts.types, &mut body, entry, captures)?;
    entry_owner(&mut body, entry);
    facts
        .aggregates
        .prepare(&mut facts.types, body.locals[0].ty)?;
    facts.aggregates.prepare(&mut facts.types, entry.result)?;
    let context = add_context(&facts.types, &mut body)?;
    let stages = prepare_stages(facts, &mut body, &suspensions, points)?;
    let source = source::Original::take(&mut body, captures, points[points.len() - 1].block)?;
    let sites: Box<[_]> = stages.iter().map(|stage| stage.evidence).collect();
    let flow = Flow {
        graph: Graph::checked(&sites)?,
        context,
        guards,
    };
    generate(facts, &mut body, entry, &source, &stages, &flow)?;
    finish_poll(
        facts,
        body,
        contract,
        entry,
        origin,
        Identity::SuspendingPoll {
            instance: entry.method.instance(),
            sites,
            guards,
        },
    )
}

fn prepay(facts: &Declarations, body: &Body, points: &[AwaitPoint]) -> Result<(), &'static str> {
    use crate::support::retained::Growth;
    let sites = points.len();
    let locals = body.locals.len().saturating_mul(sites);
    let saved = points.iter().fold(0_usize, |sum, point| {
        sum.saturating_add(point.live_after.len())
    });
    let statements = body.statements.len();
    let mut growth = Growth::default();
    growth.include(Growth::vector::<Local>(
        body.locals.len(),
        body.locals.capacity(),
        locals.saturating_add(sites + 2),
    ));
    growth.include(Growth::vector::<Projection>(
        0,
        0,
        body.locals.len() + 4 + 2 * sites + saved,
    ));
    growth.include(Growth::vector::<Value>(
        body.values.len(),
        body.values.capacity(),
        sites * 20 + saved,
    ));
    growth.include(Growth::vector::<Statement>(
        0,
        0,
        statements + sites * 48 + 4 * saved + locals + 3 * body.locals.len(),
    ));
    growth.include(Growth::vector::<crate::body::ir::Block>(
        0,
        0,
        sites * 6 + 2 + body.blocks.len(),
    ));
    growth.include(Growth::vector::<ValueId>(
        body.arguments.len(),
        body.arguments.capacity(),
        sites * 3 + 1,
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
    let exits = body
        .storage
        .as_ref()
        .map_or(0, |storage| storage.exits.len());
    growth.include(Growth::vector::<Exit>(0, 0, 2 * exits + sites + 1));
    let observations = statements
        .saturating_mul(4)
        .saturating_add(body.values.len() * 2);
    facts.charge_caller_inputs(
        growth.work.saturating_add(observations).saturating_add(512),
        growth.bytes.saturating_add(size_of::<Constructed>()),
    )
}

fn add_context(types: &Store, body: &mut Body) -> Result<ProjectionId, &'static str> {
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
    suspensions: &[Suspension],
    points: &[AwaitPoint],
) -> Result<Vec<Stage>, &'static str> {
    let captures = suspensions[0].captures;
    let mut field = captures + 1;
    let mut source_first = BlockId(0);
    let mut source_start = captures;
    let mut entry = BlockId(index(suspensions.len())? + 1);
    let mut stages = Vec::with_capacity(points.len());
    let locals = body.locals.split_off(2);
    let mut entry_offset = append_locals(body, &locals, suspensions[0].live_locals)?;
    for (ordinal, (mut suspension, point)) in suspensions.iter().copied().zip(points).enumerate() {
        let resumed_locals = suspensions
            .get(ordinal + 1)
            .map_or(index(locals.len())?, |next| next.live_locals);
        let resumed_offset = append_locals(body, &locals, resumed_locals)?;
        suspension.signature = context_signature(
            facts,
            suspension.signature,
            body.locals[CONTEXT.0 as usize].ty,
        )?;
        let ty = body.values[suspension.converted.0 as usize].ty;
        let child = frame_field(&facts.types, body, &mut field, ty)?;
        let saved = prepare_slots(
            &facts.types,
            body,
            point,
            suspension,
            entry_offset,
            &mut field,
        )?;
        let result = result_local(facts, body, suspension)?;
        stages.push(Stage {
            evidence: SiteEvidence {
                suspension,
                source_first,
                source_start,
                entry,
                entry_offset,
                resumed_offset,
                child,
            },
            saved,
            result,
        });
        entry.0 += 5 + suspension.source_block.0 - source_first.0;
        source_first = suspension.source_block;
        source_start = suspension.source_end + 2;
        entry_offset = resumed_offset;
    }
    Ok(stages)
}

fn append_locals(body: &mut Body, locals: &[Local], count: u32) -> Result<u32, &'static str> {
    let offset = index(body.locals.len())?;
    let locals = locals
        .get(..count as usize)
        .ok_or("poll changed its checked local inventory")?;
    body.locals.extend(locals.iter().map(|local| {
        let mut local = *local;
        if let Some(parent) = &mut local.storage_parent
            && *parent != CONTEXT
        {
            parent.0 += offset - 2;
        }
        local
    }));
    Ok(offset)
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
    types: &Store,
    body: &mut Body,
    point: &AwaitPoint,
    suspension: Suspension,
    offset: u32,
    field: &mut u32,
) -> Result<Vec<Slot>, &'static str> {
    point
        .live_after
        .iter()
        .map(|&place| {
            let Place::Local(local) = place else {
                return Err("suspending poll requires saved scalar locals");
            };
            if local.0 >= suspension.live_locals {
                return Err("suspending poll changed a saved local's actual lifetime");
            }
            let ty = body.locals[(offset + local.0) as usize].ty;
            if !super::super::framing::native_scalar(types, ty) {
                return Err("suspending poll requires saved scalar locals");
            }
            Ok(Slot {
                source: local,
                projection: frame_field(types, body, field, ty)?,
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

struct Transition<'a> {
    graph: Graph<'a>,
    ordinal: u32,
    context: ProjectionId,
    running: ValueId,
    returned: ValueId,
    pending: ValueId,
}

struct Flow<'a> {
    graph: Graph<'a>,
    context: ProjectionId,
    guards: FutureGuards,
}

fn generate(
    facts: &mut Declarations,
    body: &mut Body,
    entry: &Entry,
    source: &source::Original,
    stages: &[Stage],
    flow: &Flow<'_>,
) -> Result<(), &'static str> {
    let &Flow {
        graph,
        context,
        guards,
    } = flow;
    let mut emit = Emit { body, start: 0 };
    let [state, dormant, running, returned, first_pending] = prelude(&mut emit)?;
    emit.statement(Action::Project(context));
    for stage in stages {
        emit.statement(Action::Project(stage.evidence.child));
        for slot in &stage.saved {
            emit.statement(Action::Project(slot.projection));
        }
    }
    let mut resume_states = Vec::with_capacity(stages.len());
    resume_states.push(first_pending);
    for ordinal in 1..graph.count {
        resume_states.push(emit.number(u128::from(ordinal + 3))?);
    }
    let first = emit.is(state, dormant)?;
    emit.block(Terminator::Branch {
        condition: first,
        yes: graph.site(0, ENTER),
        no: BlockId(1),
    })?;
    for (ordinal, &pending) in (0..graph.count).zip(&resume_states) {
        let condition = emit.is(state, pending)?;
        let next = if ordinal + 1 == graph.count {
            graph.invalid()
        } else {
            BlockId(ordinal + 2)
        };
        emit.block(Terminator::Branch {
            condition,
            yes: graph.site(ordinal, RESUME),
            no: next,
        })?;
    }
    for ((ordinal, stage), pending) in (0..graph.count).zip(stages).zip(resume_states) {
        let transition = Transition {
            graph,
            ordinal,
            context,
            running,
            returned,
            pending,
        };
        generate_stage(facts, &mut emit, entry, source, stage, &transition)?;
    }
    super::super::invalid_poll::append(facts, emit.body, state, returned, guards)
}

fn generate_stage(
    facts: &mut Declarations,
    emit: &mut Emit<'_>,
    entry: &Entry,
    source: &source::Original,
    stage: &Stage,
    next: &Transition<'_>,
) -> Result<(), &'static str> {
    begin_child(emit, source, stage, next)?;
    emit.state(next.running);
    emit.block(Terminator::Jump(next.graph.site(next.ordinal, POLL)))?;
    let evidence = stage.evidence;
    let polled = inner_poll(
        facts,
        emit,
        evidence.suspension,
        evidence.child,
        next.context,
    )?;
    emit.statement(Action::StorageLive(stage.result));
    emit.statement(Action::Store {
        place: Place::Local(stage.result),
        value: polled,
    });
    let ready = emit.value(
        BOOL,
        Rvalue::IsVariant {
            place: Place::Local(stage.result),
            variant: entry.ready,
        },
    )?;
    emit.block(Terminator::Branch {
        condition: ready,
        yes: next.graph.site(next.ordinal, READY),
        no: next.graph.site(next.ordinal, PENDING),
    })?;
    ready_child(facts, emit, entry, source, stage, next)?;
    emit.statement(Action::StorageDead(stage.result));
    emit.state(next.pending);
    let fields = emit.arguments(&[])?;
    let output = emit.value(
        entry.result,
        Rvalue::Aggregate {
            variant: Some(entry.pending),
            fields,
        },
    )?;
    finish(emit, output)
}

fn begin_child(
    emit: &mut Emit<'_>,
    source: &source::Original,
    stage: &Stage,
    next: &Transition<'_>,
) -> Result<(), &'static str> {
    let evidence = stage.evidence;
    let suspension = evidence.suspension;
    if next.ordinal == 0 {
        emit.state(next.running);
        for ordinal in 0..suspension.captures {
            let target = LocalId(ordinal + evidence.entry_offset);
            let projection = ProjectionId(ordinal + 3);
            emit.statement(Action::StorageLive(target));
            emit.statement(Action::Project(projection));
            emit.statement(Action::FutureTake { projection, target });
        }
    }
    authored_prefix(emit, source, next.graph, next.ordinal, evidence)?;
    let start = if evidence.source_first == suspension.source_block {
        evidence.source_start
    } else {
        source.block(suspension.source_block)?.start
    };
    source.append(
        emit,
        suspension.source_block,
        start..suspension.source_end,
        evidence.entry_offset,
    )?;
    source.relocate(
        emit,
        suspension.source_block,
        suspension.source_end..suspension.source_end + 1,
    )?;
    emit.statement(Action::Store {
        place: Place::Projection(evidence.child),
        value: suspension.converted,
    });
    for slot in &stage.saved {
        let local = LocalId(slot.source.0 + evidence.entry_offset);
        let ty = emit.body.locals[local.0 as usize].ty;
        let value = emit.value(ty, Rvalue::Read(Place::Local(local)))?;
        emit.statement(Action::Store {
            place: Place::Projection(slot.projection),
            value,
        });
    }
    if suspension.live_locals != 0 {
        let first = LocalId(evidence.entry_offset);
        let last = LocalId(evidence.entry_offset + suspension.live_locals - 1);
        emit.statement(Action::end_storage(first, last));
    }
    emit.block(Terminator::Jump(next.graph.site(next.ordinal, POLL)))
}

fn authored_prefix(
    emit: &mut Emit<'_>,
    source: &source::Original,
    graph: Graph<'_>,
    stage: u32,
    site: SiteEvidence,
) -> Result<(), &'static str> {
    for ordinal in site.source_first.0..site.suspension.source_block.0 {
        let original = BlockId(ordinal);
        let block = source.block(original)?;
        let start = if original == site.source_first {
            site.source_start
        } else {
            block.start
        };
        source.append(emit, original, start..block.end, site.entry_offset)?;
        source.branch(emit, original, block, graph.prefix_map(stage))?;
    }
    Ok(())
}

fn ready_child(
    facts: &Declarations,
    emit: &mut Emit<'_>,
    entry: &Entry,
    source: &source::Original,
    stage: &Stage,
    next: &Transition<'_>,
) -> Result<(), &'static str> {
    let evidence = stage.evidence;
    let suspension = evidence.suspension;
    for local in 0..suspension.live_locals {
        emit.statement(Action::StorageLive(LocalId(
            evidence.resumed_offset + local,
        )));
    }
    for slot in &stage.saved {
        emit.statement(Action::FutureTake {
            projection: slot.projection,
            target: LocalId(evidence.resumed_offset + slot.source.0),
        });
    }
    ready_payload(facts, emit, stage.result, suspension.awaited, entry)?;
    let await_statement = suspension.source_end + 1;
    source.append(
        emit,
        suspension.source_block,
        await_statement..await_statement + 1,
        evidence.resumed_offset,
    )?;
    emit.statement(Action::StorageDead(stage.result));
    if next.ordinal + 1 < next.graph.count {
        return emit.block(Terminator::Jump(next.graph.site(next.ordinal + 1, ENTER)));
    }
    authored_suffix(
        emit,
        source,
        next.graph,
        await_statement + 1,
        evidence.resumed_offset,
    )?;
    let fields = emit.arguments(&[suspension.completion])?;
    let output = emit.value(
        entry.result,
        Rvalue::Aggregate {
            variant: Some(entry.ready),
            fields,
        },
    )?;
    emit.state(next.returned);
    finish(emit, output)
}

fn authored_suffix(
    emit: &mut Emit<'_>,
    source: &source::Original,
    graph: Graph<'_>,
    start: u32,
    offset: u32,
) -> Result<(), &'static str> {
    let original = BlockId(graph.last_await);
    source.append(emit, original, start..source.continuation.end, offset)?;
    if graph.suffix != 0 {
        let targets = graph.suffix_map();
        source.branch(emit, original, &source.continuation, targets)?;
        for (ordinal, block) in (targets.first..=targets.last).zip(&source.suffix) {
            let original = BlockId(ordinal);
            source.append(emit, original, block.start..block.end, offset)?;
            if ordinal != targets.last {
                source.branch(emit, original, block, targets)?;
            }
        }
    }
    source.relocate(
        emit,
        BlockId(graph.last_await + graph.suffix),
        source.end()..source.end() + 1,
    )
}

fn finish(emit: &mut Emit<'_>, output: ValueId) -> Result<(), &'static str> {
    crate::body::build::finish_factory_through(emit.body, emit.start, output, Some(CONTEXT))?;
    emit.start = index(emit.body.statements.len())?;
    Ok(())
}

pub(in crate::body::coroutines) fn require_original(
    sites: &[SiteEvidence],
    original: &Body,
    body: &Body,
) -> Result<(), &'static str> {
    let graph = Graph::checked(sites)?;
    if original.blocks.len() != (graph.last_await + graph.suffix) as usize + 1 {
        return Err("suspending poll changed its authored block inventory");
    }
    let mut inventory = source::Inventory::new(original);
    for (ordinal, site) in (0..graph.count).zip(sites) {
        let suspension = site.suspension;
        let actual = inventory.next(
            suspension.source_block,
            suspension.awaited,
            suspension.source_end + 1,
        )?;
        if !same_source(actual, suspension) {
            return Err("generated poll changed one of its checked suspension sites");
        }
        require_prefix(original, body, graph, ordinal, *site)?;
        let begin = &body.blocks[graph.last_prefix(ordinal).0 as usize];
        let synthetic = if ordinal == 0 && site.source_first == suspension.source_block {
            1 + 3 * suspension.captures
        } else {
            0
        };
        let source_start = if site.source_first == suspension.source_block {
            site.source_start
        } else {
            original.blocks[suspension.source_block.0 as usize].start
        };
        let source = &original.statements[source_start as usize..suspension.source_end as usize];
        source::require_retained(
            body,
            (begin.start + synthetic) as usize,
            source,
            site.entry_offset,
        )?;
        let ready = &body.blocks[graph.site(ordinal, READY).0 as usize];
        let restored = body
            .statements(ready)
            .iter()
            .position(|stmt| stmt.action == Action::Evaluate(suspension.awaited))
            .ok_or("suspending poll lost its authored await result")?;
        let start = ready.start as usize + restored;
        let await_at = suspension.source_end as usize + 1;
        source::require_retained(
            body,
            start,
            &original.statements[await_at..=await_at],
            site.resumed_offset,
        )?;
        if ordinal + 1 == graph.count {
            require_suffix(original, body, graph, *site, start + 2)?;
        }
    }
    Ok(())
}

fn require_prefix(
    original: &Body,
    body: &Body,
    graph: Graph<'_>,
    stage: u32,
    site: SiteEvidence,
) -> Result<(), &'static str> {
    let start = site.source_first.0;
    for block in start..site.suspension.source_block.0 {
        let source = &original.blocks[block as usize];
        let generated = &body.blocks[(site.entry.0 + (block - start)) as usize];
        let source_start = if block == start {
            site.source_start
        } else {
            source.start
        };
        let synthetic = if stage == 0 && block == 0 {
            1 + 3 * site.suspension.captures
        } else {
            0
        };
        let statements = original
            .statements
            .get(source_start as usize..source.end as usize)
            .ok_or("suspending poll lost its authored prefix statements")?;
        source::require_retained(
            body,
            (generated.start + synthetic) as usize,
            statements,
            site.entry_offset,
        )?;
        if generated.terminator != graph.prefix_map(stage).terminator(source.terminator)?
            || generated.source != source.source
            || generated.end != generated.start + synthetic + index(statements.len())?
        {
            return Err("suspending poll changed its authored branch");
        }
    }
    Ok(())
}

fn require_suffix(
    original: &Body,
    body: &Body,
    graph: Graph<'_>,
    site: SiteEvidence,
    start: usize,
) -> Result<(), &'static str> {
    let head = &original.blocks[graph.last_await as usize];
    let from = site.suspension.source_end as usize + 2;
    source::require_retained(
        body,
        start,
        &original.statements[from..head.end as usize],
        site.resumed_offset,
    )?;
    if graph.suffix == 0 {
        return Ok(());
    }
    let targets = graph.suffix_map();
    let resumed = &body.blocks[graph.site(graph.count - 1, READY).0 as usize];
    if resumed.terminator != targets.terminator(head.terminator)? || resumed.source != head.source {
        return Err("suspending poll changed the resumed source branch");
    }
    for ordinal in targets.first..=targets.last {
        let source = &original.blocks[ordinal as usize];
        let generated = &body.blocks[(targets.destination + ordinal - targets.first) as usize];
        source::require_retained(
            body,
            generated.start as usize,
            original.statements(source),
            site.resumed_offset,
        )?;
        if ordinal != targets.last
            && (generated.terminator != targets.terminator(source.terminator)?
                || generated.source != source.source
                || generated.end - generated.start != source.end - source.start)
        {
            return Err("suspending poll changed an authored continuation branch");
        }
    }
    Ok(())
}

fn same_source(actual: Suspension, selected: Suspension) -> bool {
    actual.source_block == selected.source_block
        && actual.source_blocks == selected.source_blocks
        && actual.source_end == selected.source_end
        && actual.captures == selected.captures
        && actual.live_locals == selected.live_locals
        && actual.converted == selected.converted
        && actual.method == selected.method
        && actual.completion == selected.completion
}

pub(in crate::body::coroutines) fn validate(
    types: &Store,
    body: &Body,
    permit: &Permit,
    sites: &[SiteEvidence],
    guards: FutureGuards,
) -> Result<(), &'static str> {
    let graph = Graph::checked(sites)?;
    if body.source != permit.source.into()
        || body.instance != permit.instance()
        || body.const_context
        || !types.has_suspension_frame(permit.future)
        || !matches!(body.owner, Owner::FutureEntry { key, signature, execution } if
            Some(key) == permit.entry() && signature == permit.public && execution == permit.execution)
        || body.blocks.len() <= graph.invalid().0 as usize
        || !matches!(body.blocks[0].terminator, Terminator::Branch { yes, no: BlockId(1), .. } if yes == graph.site(0, ENTER))
    {
        return Err("suspending poll lost its checked frame, dispatcher or actual entry");
    }
    for (ordinal, site) in (0..graph.count).zip(sites) {
        validate_site(types, body, graph, ordinal, *site)?;
    }
    let state = state_input(body, 5, |kind| {
        matches!(kind, Rvalue::Read(Place::Projection(super::STATE)))
    })?;
    let returned = state_input(body, 8, |kind| {
        matches!(kind, Rvalue::Scalar(id)
        if matches!(body.scalars.get(id.0 as usize), Some(crate::sema::model::Scalar::Integer(2))))
    })?;
    super::super::invalid_poll::validate(types, body, graph.invalid().0, state, returned, guards)
}

fn state_input(
    body: &Body,
    at: usize,
    kind: impl FnOnce(Rvalue) -> bool,
) -> Result<ValueId, &'static str> {
    let Some(Action::Evaluate(id)) = body.statements.get(at).map(|stmt| stmt.action) else {
        return Err("suspending poll lost its generated state input");
    };
    if body
        .values
        .get(id.0 as usize)
        .is_none_or(|value| !kind(value.kind))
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
    let term = |phase| body.blocks[graph.site(ordinal, phase).0 as usize].terminator;
    let site = evidence.suspension;
    let dispatch_next = if ordinal + 1 == graph.count {
        graph.invalid()
    } else {
        BlockId(ordinal + 2)
    };
    let begin = &body.blocks[graph.last_prefix(ordinal).0 as usize];
    let poll = &body.blocks[graph.site(ordinal, POLL).0 as usize];
    if super::super::framing::field(types, body, child)? <= site.captures
        || !matches!(body.blocks[(ordinal + 1) as usize].terminator, Terminator::Branch { yes, no, .. }
            if yes == graph.site(ordinal, RESUME) && no == dispatch_next)
        || !matches!((begin.terminator, term(RESUME)), (Terminator::Jump(start), Terminator::Jump(resume))
            if start == graph.site(ordinal, POLL) && resume == start)
        || !matches!(poll.terminator, Terminator::Branch { yes, no, .. }
            if yes == graph.site(ordinal, READY) && no == graph.site(ordinal, PENDING))
        || !matches!(term(PENDING), Terminator::Return(_))
        || !body.statements(begin).iter().any(|stmt| stmt.action ==
            Action::Store { place: Place::Projection(evidence.child), value: site.converted })
        || !body.statements(poll).iter().any(|stmt| matches!(stmt.action, Action::Evaluate(id)
            if matches!(body.values.get(id.0 as usize).map(|value| value.kind), Some(Rvalue::Call { callee, signature, .. })
                if callee == site.method && signature == site.signature)))
    {
        return Err("suspending poll changed an authored child or its dispatch");
    }
    let ready = term(READY);
    let valid = if ordinal + 1 == graph.count {
        let completed = graph.site(ordinal, READY).0 + graph.suffix;
        matches!(
            body.blocks[completed as usize].terminator,
            Terminator::Return(_)
        )
    } else {
        matches!(ready, Terminator::Jump(target) if target == graph.site(ordinal + 1, ENTER))
    };
    if !valid {
        return Err("suspending poll changed an authored continuation edge");
    }
    Ok(())
}

fn ready_payload(
    facts: &Declarations,
    emit: &mut Emit<'_>,
    result: LocalId,
    awaited: ValueId,
    entry: &Entry,
) -> Result<(), &'static str> {
    let field = facts
        .members
        .variants
        .get(entry.ready.0 as usize)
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
