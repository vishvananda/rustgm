//! Exceptional exits from selected cases use that case's checked suffix.
use super::{
    super::{
        Body, Dispatch, Emit, Entry, FutureGuards, Program, ProjectionId, ShortLoans, Store,
        Terminator, async_region_inventory, child_constructor, dispatch, finish_state, tails,
        unwind,
    },
    Layout, Schedule, Step, emit_transfer,
};
use crate::{
    body::ir::{BlockId, ValueId},
    sema::{compiler_items::compiler_cleanup_plan, model::Declarations},
    types::destruction::NeedsDrop,
};

pub(super) struct Evidence {
    suffixes: unwind::SuffixLayout,
    operations: Box<[unwind::Edge]>,
    tails: Box<[unwind::CheckedTail]>,
}

struct Selected<'a> {
    emit: Emit<'a>,
    root: ProjectionId,
    fields: &'a [ProjectionId],
    suffixes: &'a unwind::SuffixLayout,
    pending: std::slice::Iter<'a, tails::Operation>,
    edges: Vec<unwind::Edge>,
}

pub(in crate::body::coroutines::suspending_poll::compiled_drop) fn generate_unwind(
    facts: &mut Declarations,
    body: &mut Body,
    entry: &Entry,
    guards: FutureGuards,
    context: ProjectionId,
    (program, schedule): (&Program, &Schedule),
    loans: &mut ShortLoans<'_>,
) -> Result<super::Evidence, &'static str> {
    let (_, target) = facts
        .compiler_drop_application(entry.frame)?
        .ok_or("selected unwinding cleanup lost its actual dropee")?;
    let plan = compiler_cleanup_plan(facts, target)
        .map_err(|_| "selected unwinding cleanup lost its checked plan")?;
    let topology = tails::Topology::build(&plan, facts)?;
    let mut layout = Layout::new(schedule, program.stages.len(), true)?;
    let mut next = layout.invalid.0;
    let suffixes = unwind::SuffixLayout::new(&topology, &mut next)?;
    layout.invalid = BlockId(next);
    facts.charge_caller_inputs(next as usize, (next as usize).saturating_mul(1024))?;
    let (root, fields) =
        unwind::shared_fields(facts, body, program.capture_field, &topology.fields)?;
    facts.prepare_opaque_storage()?;
    let mut selected = Selected {
        emit: Emit {
            body,
            start: 0,
            owned_result: false,
        },
        root,
        fields: &fields,
        suffixes: &suffixes,
        pending: topology.operations.iter(),
        edges: Vec::with_capacity(topology.operations.len()),
    };
    let (codes, pending) = dispatch(
        &mut selected.emit,
        context,
        &program.stages,
        layout.at(0),
        layout.invalid,
        Some(program.capture_field),
        |i| layout.lanes[i as usize].poll,
    )?;
    let stores = selected.operations(
        facts,
        entry,
        context,
        (&layout, schedule, program),
        (codes, &pending),
    )?;
    finish_state(&mut selected.emit, entry.result, entry.ready, true)?;
    let tails = unwind::finish_suffixes(
        facts,
        loans,
        &mut selected.emit,
        &suffixes,
        (&topology.suffixes, root, &fields),
        true,
    )?;
    crate::body::coroutines::invalid_poll::append_with_ready(
        facts,
        selected.emit.body,
        codes.state,
        codes.returned,
        guards,
        Some(entry.ready),
    )?;
    Ok(super::Evidence {
        layout,
        stores,
        unwind: Some(Box::new(Evidence {
            operations: selected.edges.into_boxed_slice(),
            suffixes,
            tails,
        })),
    })
}

impl Selected<'_> {
    fn next(&mut self) -> Result<tails::Operation, &'static str> {
        self.pending
            .next()
            .copied()
            .ok_or("selected cleanup lost its exact exceptional edge")
    }

    fn operations(
        &mut self,
        facts: &mut Declarations,
        entry: &Entry,
        context: ProjectionId,
        (layout, schedule, program): (&Layout, &Schedule, &Program),
        (codes, pending): (Dispatch, &[ValueId]),
    ) -> Result<Box<[u32]>, &'static str> {
        let mut needs = NeedsDrop::sparse_ordinary(
            facts
                .destructors
                .implementations()
                .iter()
                .map(|row| row.item),
        );
        let mut stores = vec![0; program.stages.len()];
        for (position, &step) in schedule.steps.iter().enumerate() {
            let after = layout.at(position + 1);
            match step {
                Step::Child(index) => {
                    let stage = &program.stages[index];
                    let owned = async_region_inventory(facts, &mut needs, stage)?;
                    let lane = unwind_lane(layout.lanes[index]);
                    stores[index] = child_constructor(&mut self.emit, stage, codes.running, owned)?;
                    self.emit.block(Terminator::Jump(lane.poll))?;
                    let operation = self.next()?;
                    let edge = unwind::poll_stage(
                        facts,
                        &mut self.emit,
                        entry,
                        stage,
                        (context, codes.running, pending[index]),
                        lane,
                        (after, self.suffixes.target(operation.suffix)),
                    )?;
                    self.edges.push(edge);
                }
                Step::Sync { group, index } => self.sync(
                    program,
                    (group, index),
                    layout.at(position),
                    after,
                    codes.running,
                )?,
                step => emit_transfer(&mut self.emit, schedule, layout, after, step)?,
            }
        }
        if self.pending.next().is_some() {
            return Err("selected cleanup retained an unexecuted exceptional edge");
        }
        self.emit.state(codes.returned);
        Ok(stores.into_boxed_slice())
    }

    fn sync(
        &mut self,
        program: &Program,
        (group, index): (usize, usize),
        at: BlockId,
        success: BlockId,
        running: ValueId,
    ) -> Result<(), &'static str> {
        let op = self.next()?;
        let step = &program.sync_group(group)?.1[index];
        let field = op.field.map_or(self.root, |field| self.fields[field]);
        self.emit.state(running);
        unwind::project_parked(&mut self.emit, self.root, field)?;
        unwind::sync_call(&mut self.emit, step, field)?;
        let edge = unwind::Edge {
            at,
            success,
            failure: self.suffixes.target(op.suffix),
            call: step.call,
        };
        self.emit.block(edge.terminator())?;
        self.edges.push(edge);
        Ok(())
    }
}

pub(super) fn unwind_lane(lane: super::PollLane) -> unwind::StageBlocks {
    unwind::StageBlocks {
        init: lane.init,
        construct: lane.init,
        poll: lane.poll,
        inspect: BlockId(lane.poll.0 + 1),
        pending: lane.pending,
    }
}

impl Evidence {
    pub(super) fn require(&self, body: &Body) -> Result<(), &'static str> {
        self.suffixes.require_terminals(body)?;
        for &operation in &self.operations {
            operation.require(body)?;
        }
        for suffix in &self.tails {
            suffix.require(body)?;
        }
        Ok(())
    }
}
