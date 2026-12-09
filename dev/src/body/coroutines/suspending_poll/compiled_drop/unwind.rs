//! Poll a recursive cleanup with real exceptional successors and common tails.
use super::{
    Action, BlockId, Body, BorrowKind, Call, Dispatch, Emit, Entry, FutureGuards, Kind, Place,
    Program, ProjectionId, ProjectionKind, Rvalue, ShortLoans, Stage, SyncStep, Terminator, TypeId,
    async_region_inventory, child_constructor, index, parked_root, prelude, project,
    require_branch, require_return, require_state_test, require_state_write, requires_call,
    sync_step, tails,
};
use crate::{
    body::coroutines::invalid_poll,
    sema::{
        compiler_items::{AsyncCleanupMethod, AsyncCleanupOperation, compiler_cleanup_plan},
        model::Declarations,
    },
    types::{Store, destruction::NeedsDrop},
};

#[derive(Clone, Copy)]
pub(super) struct StageBlocks {
    pub(super) init: BlockId,
    pub(super) construct: BlockId,
    pub(super) poll: BlockId,
    pub(super) inspect: BlockId,
    pub(super) pending: BlockId,
}

struct Layout {
    stages: Box<[StageBlocks]>,
    tail: BlockId,
    done: BlockId,
    suffixes: SuffixLayout,
    invalid: BlockId,
}

pub(super) struct Evidence {
    graph: Layout,
    starts: Box<[u32]>,
    /// Actual exceptional edge for each checked source operation, in order.
    operations: Box<[Edge]>,
    /// Compact synchronized suffixes preserve the first exception.
    tails: Box<[CheckedTail]>,
}

#[derive(Clone, Copy)]
pub(super) struct Edge {
    pub(super) at: BlockId,
    pub(super) success: BlockId,
    pub(super) failure: BlockId,
    pub(super) call: Call,
}

pub(super) struct SuffixLayout {
    blocks: Box<[Option<BlockId>]>,
    resume: BlockId,
    abort: BlockId,
}

pub(super) enum CheckedTail {
    Call(Edge),
    Test {
        at: BlockId,
        place: ProjectionId,
        variant: crate::sema::members::VariantId,
        yes: BlockId,
        no: BlockId,
    },
}

impl Layout {
    fn new(program: &Program, topology: &tails::Topology) -> Result<Self, &'static str> {
        let mut next = index(program.stages.len())?
            .checked_add(1)
            .ok_or("too many cleanup blocks")?;
        let mut stages = Vec::with_capacity(program.stages.len());
        for stage in &program.stages {
            let init = advance(&mut next, index(stage.before.len())?)?;
            let construct = advance(&mut next, 4)?;
            stages.push(StageBlocks {
                init,
                construct,
                poll: BlockId(construct.0 + 1),
                inspect: BlockId(construct.0 + 2),
                pending: BlockId(construct.0 + 3),
            });
        }
        let tail = advance(
            &mut next,
            index(program.tail.as_ref().map_or(0, |(_, steps)| steps.len()))?,
        )?;
        let done = advance(&mut next, 1)?;
        let suffixes = SuffixLayout::new(topology, &mut next)?;
        let invalid = advance(&mut next, 3)?;
        Ok(Self {
            stages: stages.into_boxed_slice(),
            tail,
            done,
            suffixes,
            invalid,
        })
    }

    fn cleanup(&self, target: Option<usize>) -> BlockId {
        self.suffixes.target(target)
    }

    fn init(&self, stage: usize) -> BlockId {
        self.stages.get(stage).map_or(self.tail, |stage| stage.init)
    }
}

impl SuffixLayout {
    pub(super) fn new(topology: &tails::Topology, next: &mut u32) -> Result<Self, &'static str> {
        let blocks = topology
            .active_suffixes()
            .into_iter()
            .map(|active| {
                if active {
                    advance(next, 1).map(Some)
                } else {
                    Ok(None)
                }
            })
            .collect::<Result<Box<[_]>, _>>()?;
        let resume = advance(next, 1)?;
        let abort = advance(next, 1)?;
        Ok(Self {
            blocks,
            resume,
            abort,
        })
    }

    pub(super) fn target(&self, continuation: Option<usize>) -> BlockId {
        continuation
            .and_then(|id| self.blocks[id])
            .unwrap_or(self.resume)
    }

    pub(super) fn require_terminals(&self, body: &Body) -> Result<(), &'static str> {
        if body
            .blocks
            .get(self.resume.0 as usize)
            .map(|row| row.terminator)
            != Some(Terminator::Resume)
            || body
                .blocks
                .get(self.abort.0 as usize)
                .map(|row| row.terminator)
                != Some(Terminator::Panic)
        {
            return Err("async unwind changed its terminal outcomes");
        }
        Ok(())
    }
}

pub(super) fn advance(next: &mut u32, count: u32) -> Result<BlockId, &'static str> {
    let id = BlockId(*next);
    *next = next
        .checked_add(count)
        .ok_or("too many async cleanup blocks")?;
    Ok(id)
}

struct Generation<'a> {
    emit: Emit<'a>,
    graph: &'a Layout,
    program: &'a Program,
    positions: std::slice::Iter<'a, tails::Operation>,
    fields: &'a [ProjectionId],
    root: ProjectionId,
    operations: Vec<Edge>,
}

pub(super) fn generate(
    facts: &mut Declarations,
    body: &mut Body,
    entry: &Entry,
    guards: FutureGuards,
    context: ProjectionId,
    program: &Program,
    loans: &mut ShortLoans<'_>,
) -> Result<Evidence, &'static str> {
    let (_, target) = facts
        .compiler_drop_application(entry.frame)?
        .ok_or("unwinding cleanup lacks its actual dropee")?;
    let plan = compiler_cleanup_plan(facts, target)
        .map_err(|_| "unwinding cleanup lacks its checked recipe")?;
    let topology = tails::Topology::build(&plan, facts)?;
    let graph = Layout::new(program, &topology)?;
    facts.charge_caller_inputs(graph.invalid.0 as usize, graph.invalid.0 as usize * 1024)?;
    let (root, fields) = shared_fields(facts, body, program.capture_field, &topology.fields)?;
    facts.prepare_opaque_storage()?;
    let mut generation = Generation {
        emit: Emit {
            body,
            start: 0,
            owned_result: false,
        },
        graph: &graph,
        program,
        positions: topology.operations.iter(),
        fields: &fields,
        root,
        operations: Vec::with_capacity(topology.operations.len()),
    };
    let (codes, pending) = generation.dispatch(context)?;
    let starts = generation.normal(facts, entry, context, codes, &pending)?;
    let tails = finish_suffixes(
        facts,
        loans,
        &mut generation.emit,
        &graph.suffixes,
        (&topology.suffixes, root, &fields),
        false,
    )?;
    invalid_poll::append_with_ready(
        facts,
        generation.emit.body,
        codes.state,
        codes.returned,
        guards,
        Some(entry.ready),
    )?;
    let operations = generation.operations.into_boxed_slice();
    Ok(Evidence {
        graph,
        starts,
        operations,
        tails,
    })
}

pub(super) fn shared_fields(
    facts: &Declarations,
    body: &mut Body,
    field: ProjectionId,
    fields: &[tails::Field],
) -> Result<(ProjectionId, Vec<ProjectionId>), &'static str> {
    let root = parked_root(&facts.types, body, field)?;
    let mut ids = Vec::with_capacity(fields.len());
    for &field in fields {
        let base = field.parent.map_or(root, |i| ids[i]);
        ids.push(project(
            body,
            Place::Projection(base),
            field.selection.into(),
            field.ty,
        )?);
    }
    Ok((root, ids))
}

impl Generation<'_> {
    fn dispatch(
        &mut self,
        context: ProjectionId,
    ) -> Result<(Dispatch, Vec<crate::body::ir::ValueId>), &'static str> {
        let [state, dormant, running, returned, first] = prelude(&mut self.emit)?;
        self.emit.statement(Action::Project(context));
        for stage in &self.program.stages {
            self.emit.statement(Action::Project(stage.field));
        }
        self.emit
            .statement(Action::Project(self.program.capture_field));
        self.emit.statement(Action::Project(self.root));
        for &field in self.fields {
            self.emit.statement(Action::Project(field));
        }
        let mut pending = vec![first];
        for stage in 1..self.program.stages.len() {
            pending.push(self.emit.number(u128::from(index(stage)? + 3))?);
        }
        let condition = self.emit.is(state, dormant)?;
        self.emit.block(Terminator::Branch {
            condition,
            yes: self.graph.init(0),
            no: BlockId(1),
        })?;
        for (i, (stage, &code)) in self.graph.stages.iter().zip(&pending).enumerate() {
            let condition = self.emit.is(state, code)?;
            let no = if i + 1 == pending.len() {
                self.graph.invalid
            } else {
                BlockId(index(i)? + 2)
            };
            self.emit.block(Terminator::Branch {
                condition,
                yes: stage.poll,
                no,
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

    fn next_operation(&mut self) -> Result<tails::Operation, &'static str> {
        self.positions
            .next()
            .copied()
            .ok_or("unwind inventory omitted an executed operation")
    }

    fn sync(&mut self, steps: &[SyncStep], success: BlockId) -> Result<(), &'static str> {
        let first = index(self.emit.body.blocks.len())?;
        for (i, step) in steps.iter().enumerate() {
            let op = self.next_operation()?;
            let field = op.field.map_or(self.root, |field| self.fields[field]);
            let normal = step.path.last().copied().unwrap_or(self.root);
            if self.emit.body.projections[field.0 as usize].ty
                != self.emit.body.projections[normal.0 as usize].ty
            {
                return Err("unwinding cleanup changed the executed synchronous field");
            }
            sync_call(&mut self.emit, step, field)?;
            let at = BlockId(first + index(i)?);
            let success = if i + 1 == steps.len() {
                success
            } else {
                BlockId(at.0 + 1)
            };
            let edge = Edge {
                at,
                success,
                failure: self.graph.cleanup(op.suffix),
                call: step.call,
            };
            self.emit.block(edge.terminator())?;
            self.operations.push(edge);
        }
        Ok(())
    }

    fn normal(
        &mut self,
        facts: &mut Declarations,
        entry: &Entry,
        context: ProjectionId,
        codes: Dispatch,
        pending: &[crate::body::ir::ValueId],
    ) -> Result<Box<[u32]>, &'static str> {
        let mut needs = NeedsDrop::sparse_ordinary(
            facts
                .destructors
                .implementations()
                .iter()
                .map(|item| item.item),
        );
        let mut starts = Vec::with_capacity(self.program.stages.len());
        for (i, stage) in self.program.stages.iter().enumerate() {
            let block = self.graph.stages[i];
            if !stage.before.is_empty() {
                self.emit.state(codes.running);
                self.sync(&stage.before, block.construct)?;
            }
            let owned = async_region_inventory(facts, &mut needs, stage)?;
            let at = child_constructor(&mut self.emit, stage, codes.running, owned)?;
            starts.push(at);
            self.emit.block(Terminator::Jump(block.poll))?;
            let op = self.next_operation()?;
            let failure = self.graph.cleanup(op.suffix);
            let success = self.graph.init(i + 1);
            let edge = poll_stage(
                facts,
                &mut self.emit,
                entry,
                stage,
                (context, codes.running, pending[i]),
                block,
                (success, failure),
            )?;
            self.operations.push(edge);
        }
        if let Some((_, steps)) = &self.program.tail {
            self.sync(steps, self.graph.done)?;
        }
        if self.positions.next().is_some() {
            return Err("unwind inventory retained an unexecuted source operation");
        }
        self.emit.state(codes.returned);
        super::finish_state(&mut self.emit, entry.result, entry.ready, true)?;
        Ok(starts.into_boxed_slice())
    }
}

pub(super) fn finish_suffixes(
    facts: &mut Declarations,
    loans: &mut ShortLoans<'_>,
    emit: &mut Emit<'_>,
    graph: &SuffixLayout,
    (suffixes, root, fields): (&[tails::Continuation], ProjectionId, &[ProjectionId]),
    selected: bool,
) -> Result<Box<[CheckedTail]>, &'static str> {
    let mut evidence = Vec::new();
    for (id, suffix) in suffixes.iter().enumerate() {
        let Some(at) = graph.blocks[id] else {
            continue;
        };
        let (projection, method) = match suffix.cleanup {
            tails::Cleanup::WholeField(field) => (fields[field], None),
            tails::Cleanup::ReleaseBox { field, method } => {
                (field.map_or(root, |field| fields[field]), Some(method))
            }
            tails::Cleanup::SelectVariant {
                field,
                variant,
                chosen,
            } => {
                let place = field.map_or(root, |field| fields[field]);
                project_parked(emit, root, place)?;
                let condition = emit.value(
                    super::BOOL,
                    Rvalue::IsVariant {
                        place: Place::Projection(place),
                        variant,
                    },
                )?;
                let yes = graph.target(chosen);
                let no = graph.target(suffix.next);
                emit.block(Terminator::Branch { condition, yes, no })?;
                evidence.push(CheckedTail::Test {
                    at,
                    place,
                    variant,
                    yes,
                    no,
                });
                continue;
            }
        };
        if selected {
            project_parked(emit, root, projection)?;
        }
        let target = emit.body.projections[projection.0 as usize].ty;
        let borrow = loans.allocate(facts)?;
        let operation = method.map_or(AsyncCleanupOperation::Glue(target), |method| {
            AsyncCleanupOperation::Method(AsyncCleanupMethod::Synchronous(method))
        });
        let step = sync_step(facts, Box::new([]), operation, target, borrow)?;
        sync_call(emit, &step, projection)?;
        let edge = Edge {
            at,
            success: graph.target(suffix.next),
            failure: graph.abort,
            call: step.call,
        };
        emit.block(edge.terminator())?;
        evidence.push(CheckedTail::Call(edge));
    }
    emit.block(Terminator::Resume)?;
    emit.block(Terminator::Panic)?;
    Ok(evidence.into_boxed_slice())
}

pub(super) fn project_parked(
    emit: &mut Emit<'_>,
    root: ProjectionId,
    projection: ProjectionId,
) -> Result<(), &'static str> {
    let mut path = Vec::new();
    let mut current = projection;
    while current != root {
        let Some(Place::Projection(parent)) = emit
            .body
            .projections
            .get(current.0 as usize)
            .map(|part| part.base)
        else {
            return Err("exceptional cleanup lost its anchored field path");
        };
        if parent.0 >= current.0 {
            return Err("exceptional cleanup has a cyclic field path");
        }
        path.push(current);
        current = parent;
    }
    emit.statement(Action::Project(root));
    for part in path.into_iter().rev() {
        emit.statement(Action::Project(part));
    }
    Ok(())
}

pub(super) fn poll_stage(
    facts: &mut Declarations,
    emit: &mut Emit<'_>,
    entry: &Entry,
    stage: &Stage,
    (context, running, pending): (
        ProjectionId,
        crate::body::ir::ValueId,
        crate::body::ir::ValueId,
    ),
    block: StageBlocks,
    (yes, failure): (BlockId, BlockId),
) -> Result<Edge, &'static str> {
    emit.state(running);
    let callee = emit.value(
        stage.child.poll.item.ty(),
        Rvalue::Function(stage.child.poll.definition),
    )?;
    let polled = super::super::poll_call(
        facts,
        emit,
        callee,
        stage.child.poll.signature,
        stage.field,
        context,
    )?;
    let edge = Edge {
        at: block.poll,
        success: block.inspect,
        failure,
        call: stage.child.poll,
    };
    emit.block(edge.terminator())?;
    let place = Place::Local(stage.result);
    emit.statement(Action::StorageLive(stage.result));
    emit.statement(Action::Store {
        place,
        value: polled,
    });
    let condition = emit.value(
        super::BOOL,
        Rvalue::IsVariant {
            place,
            variant: entry.ready,
        },
    )?;
    emit.statement(Action::StorageDead(stage.result));
    emit.block(Terminator::Branch {
        condition,
        yes,
        no: block.pending,
    })?;
    emit.state(pending);
    super::finish_state(emit, entry.result, entry.pending, false)?;
    Ok(edge)
}

pub(super) fn sync_call(
    emit: &mut Emit<'_>,
    step: &SyncStep,
    field: ProjectionId,
) -> Result<(), &'static str> {
    let callee = emit.value(step.call.item.ty(), Rvalue::Function(step.call.definition))?;
    let borrow = emit.value(
        step.reference,
        Rvalue::Borrow {
            place: Place::Projection(field),
            kind: BorrowKind::Immediate,
        },
    )?;
    let arguments = emit.arguments(&[borrow])?;
    emit.value(
        TypeId::UNIT,
        Rvalue::Call {
            signature: step.call.signature,
            callee,
            arguments,
        },
    )?;
    Ok(())
}

impl Edge {
    pub(super) fn terminator(self) -> Terminator {
        Terminator::Unwind {
            normal: self.success,
            cleanup: self.failure,
        }
    }

    pub(super) fn require(self, body: &Body) -> Result<(), &'static str> {
        let block = body
            .blocks
            .get(self.at.0 as usize)
            .ok_or("missing real async unwind block")?;
        if block.terminator != self.terminator()
            || !matches!(body.statements(block).last().map(|s| s.action),
                Some(Action::Evaluate(value)) if requires_call(body, value, self.call))
        {
            return Err("generated async unwind changed the selected call or cleanup edge");
        }
        Ok(())
    }
}

impl CheckedTail {
    pub(super) fn require(&self, body: &Body) -> Result<(), &'static str> {
        match *self {
            Self::Call(edge) => edge.require(body),
            Self::Test {
                at,
                place,
                variant,
                yes,
                no,
            } => {
                let condition = require_branch(body, at, yes, no)?;
                if matches!(body.values.get(condition.0 as usize).map(|row| row.kind),
                    Some(Rvalue::IsVariant { place: Place::Projection(actual), variant: selected })
                        if actual == place && selected == variant)
                {
                    Ok(())
                } else {
                    Err("exceptional cleanup changed its checked discriminant")
                }
            }
        }
    }
}

impl Evidence {
    pub(super) fn initializes(
        &self,
        body: &Body,
        field: ProjectionId,
        i: usize,
        block: BlockId,
        before: u32,
    ) -> bool {
        self.graph
            .stages
            .get(i)
            .is_some_and(|lane| lane.construct == block)
            && self.starts.get(i) == Some(&before)
            && matches!(body.statements.get(before as usize).map(|s| s.action),
                Some(Action::Store {place: Place::Projection(actual), ..}) if actual == field)
    }

    pub(super) fn validate(
        &self,
        types: &Store,
        body: &Body,
        witness: &super::Evidence,
        guards: FutureGuards,
    ) -> Result<(), &'static str> {
        let graph = &self.graph;
        graph.suffixes.require_terminals(body)?;
        if self.starts.len() != witness.program.stages.len()
            || graph.stages.len() != self.starts.len()
        {
            return Err("async unwind changed its selected initializers or terminal outcomes");
        }
        let state = super::checked_state(body, 5, |value| {
            matches!(value, Rvalue::Read(Place::Projection(super::super::STATE)))
        })?;
        let first = require_branch(body, BlockId(0), graph.init(0), BlockId(1))?;
        require_state_test(body, first, state, 0)?;
        for (i, (stage, lane)) in witness.program.stages.iter().zip(&graph.stages).enumerate() {
            let next = if i + 1 < graph.stages.len() {
                BlockId(index(i)? + 2)
            } else {
                graph.invalid
            };
            let resume = require_branch(body, BlockId(index(i)? + 1), lane.poll, next)?;
            let pending = u128::from(index(i)? + 3);
            require_state_test(body, resume, state, pending)?;
            require_child(
                types,
                body,
                witness,
                stage,
                *lane,
                graph.init(i + 1),
                self.starts[i],
            )?;
            require_state_write(body, lane.pending, pending)?;
            require_return(body, lane.pending, witness.pending)?;
        }
        for &edge in &self.operations {
            edge.require(body)?;
        }
        for tail in &self.tails {
            tail.require(body)?;
        }
        require_state_write(body, graph.done, 2)?;
        require_return(body, graph.done, witness.ready)?;
        super::require_park_inventory(body, witness, false)?;
        let returned = super::checked_state(body, 8, |value| super::code(body, value) == Some(2))?;
        invalid_poll::validate_with_ready(
            types,
            body,
            graph.invalid.0,
            state,
            returned,
            guards,
            Some(witness.ready),
        )
    }
}

pub(super) fn require_child(
    types: &Store,
    body: &Body,
    witness: &super::Evidence,
    stage: &Stage,
    lane: StageBlocks,
    after: BlockId,
    start: u32,
) -> Result<(), &'static str> {
    super::require_capture(types, body, witness, stage.capture)?;
    require_state_write(body, lane.construct, 1)?;
    require_state_write(body, lane.poll, 1)?;
    let condition = require_branch(body, lane.inspect, after, lane.pending)?;
    if !matches!(body.values.get(condition.0 as usize).map(|value| value.kind),
            Some(Rvalue::IsVariant {place: Place::Local(actual), variant})
                if actual == stage.result && variant == witness.ready)
    {
        return Err("generated cleanup changed its actual ready test");
    }
    let block = &body.blocks[lane.construct.0 as usize];
    if block.terminator != Terminator::Jump(lane.poll)
        || block.end.checked_sub(3) != Some(start)
        || !matches!(body.statements.get(start as usize).map(|s| s.action),
                Some(Action::Store {place: Place::Projection(id), value})
                    if id == stage.field && requires_call(body, value, stage.child.constructor))
    {
        return Err("generated cleanup changed its actual child constructor");
    }
    Ok(())
}
