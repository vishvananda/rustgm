//! Variant selection is taken once along each normal cleanup path.
mod exceptional;
use super::{
    Action, BOOL, BlockId, Body, Emit, Entry, FutureGuards, Place, PollLane, Program, ProjectionId,
    Rvalue, Store, Terminator, abort_poll, async_region_inventory, child_constructor, dispatch,
    execute_sync, finish_state, index, parked_root, project_fields, project_path,
    require_abort_child, require_branch, require_capture, require_return, require_state_test,
    require_state_write, require_sync_calls,
};
use crate::{
    sema::{
        compiler_items::{AsyncCleanupChoice, AsyncCleanupPlace},
        members::VariantId,
        model::Declarations,
    },
    support::retained::Growth,
    types::TypeId,
};
pub(super) use exceptional::generate_unwind;

#[derive(Clone, Copy)]
pub(super) enum Step {
    Sync {
        group: usize,
        index: usize,
    },
    Child(usize),
    Test {
        path: usize,
        variant: VariantId,
        otherwise: usize,
    },
    Jump(usize),
    Invalid,
}

struct Branch {
    path: usize,
    last_test: Option<usize>,
    finished: Vec<usize>,
}

pub(super) struct Schedule {
    pub(super) steps: Box<[Step]>,
    pub(super) root: ProjectionId,
    pub(super) paths: Box<[Box<[ProjectionId]>]>,
}

#[derive(Default)]
pub(super) struct Builder {
    steps: Vec<Step>,
    open: Vec<Branch>,
    root: Option<ProjectionId>,
    paths: Vec<Box<[ProjectionId]>>,
}

impl Builder {
    pub(super) fn choice(
        &mut self,
        facts: &Declarations,
        body: &mut Body,
        capture: ProjectionId,
        path: &[(AsyncCleanupPlace, TypeId)],
        choice: AsyncCleanupChoice,
    ) -> Result<(), &'static str> {
        match choice {
            AsyncCleanupChoice::Begin => {
                let root = match self.root {
                    Some(root) => root,
                    None => {
                        let root = parked_root(&facts.types, body, capture)?;
                        self.root = Some(root);
                        root
                    }
                };
                let (path, _) = project_fields(facts, body, root, path)?;
                self.begin(facts, path)
            }
            AsyncCleanupChoice::Case(variant) => self.case(facts, variant),
            AsyncCleanupChoice::End => self.end(facts),
        }
    }

    pub(super) fn step(&mut self, facts: &Declarations, step: Step) -> Result<(), &'static str> {
        push(facts, &mut self.steps, step)
    }

    fn begin(
        &mut self,
        facts: &Declarations,
        path: Box<[ProjectionId]>,
    ) -> Result<(), &'static str> {
        let id = self.paths.len();
        push(facts, &mut self.paths, path)?;
        push(
            facts,
            &mut self.open,
            Branch {
                path: id,
                last_test: None,
                finished: Vec::new(),
            },
        )
    }

    fn case(&mut self, facts: &Declarations, variant: VariantId) -> Result<(), &'static str> {
        let branch = self
            .open
            .last_mut()
            .ok_or("variant cleanup case lacks an owner")?;
        Self::end_case(facts, &mut self.steps, branch)?;
        branch.last_test = Some(self.steps.len());
        push(
            facts,
            &mut self.steps,
            Step::Test {
                path: branch.path,
                variant,
                otherwise: usize::MAX,
            },
        )
    }

    fn end(&mut self, facts: &Declarations) -> Result<(), &'static str> {
        let mut branch = self
            .open
            .pop()
            .ok_or("variant cleanup join lacks a selection")?;
        Self::end_case(facts, &mut self.steps, &mut branch)?;
        // No authored enum has a valid discriminant outside its sealed cases.
        push(facts, &mut self.steps, Step::Invalid)?;
        let join = self.steps.len();
        for step in branch.finished {
            self.steps[step] = Step::Jump(join);
        }
        Ok(())
    }

    fn end_case(
        facts: &Declarations,
        steps: &mut Vec<Step>,
        branch: &mut Branch,
    ) -> Result<(), &'static str> {
        let Some(previous) = branch.last_test else {
            return Ok(());
        };
        let join = steps.len();
        push(facts, steps, Step::Jump(usize::MAX))?;
        push(facts, &mut branch.finished, join)?;
        let next = steps.len();
        let Some(Step::Test { otherwise, .. }) = steps.get_mut(previous) else {
            return Err("variant cleanup lost its tested discriminant");
        };
        *otherwise = next;
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Schedule, &'static str> {
        if !self.open.is_empty() {
            return Err("unclosed variant cleanup path");
        }
        Ok(Schedule {
            steps: self.steps.into_boxed_slice(),
            root: self.root.ok_or("variant cleanup lost its parked dropee")?,
            paths: self.paths.into_boxed_slice(),
        })
    }
}

fn push<T>(facts: &Declarations, buffer: &mut Vec<T>, value: T) -> Result<(), &'static str> {
    let growth = Growth::vector::<T>(buffer.len(), buffer.capacity(), 1);
    facts.charge_caller_inputs(growth.work, growth.bytes)?;
    buffer.push(value);
    Ok(())
}

struct Layout {
    steps: Box<[BlockId]>,
    lanes: Box<[PollLane]>,
    done: BlockId,
    invalid: BlockId,
}

impl Layout {
    fn new(schedule: &Schedule, count: usize, unwind: bool) -> Result<Self, &'static str> {
        let mut next = index(count)?
            .checked_add(1)
            .ok_or("too many selected cleanup blocks")?;
        let mut steps = Vec::with_capacity(schedule.steps.len());
        let mut lanes = vec![None; count];
        for &step in &schedule.steps {
            let init = BlockId(next);
            steps.push(init);
            let width = if matches!(step, Step::Child(_)) {
                3 + u32::from(unwind)
            } else {
                1
            };
            next = next
                .checked_add(width)
                .ok_or("too many selected cleanup blocks")?;
            if let Step::Child(index) = step {
                let lane = lanes
                    .get_mut(index)
                    .ok_or("missing selected cleanup child")?;
                if lane
                    .replace(PollLane {
                        init,
                        poll: BlockId(init.0 + 1),
                        pending: BlockId(next - 1),
                        after: BlockId(next),
                    })
                    .is_some()
                {
                    return Err("repeated selected cleanup child");
                }
            }
        }
        let done = BlockId(next);
        let invalid = BlockId(
            next.checked_add(1)
                .ok_or("too many selected cleanup blocks")?,
        );
        let lanes = lanes
            .into_iter()
            .collect::<Option<Box<[_]>>>()
            .ok_or("missing child from selected cleanup layout")?;
        Ok(Self {
            steps: steps.into_boxed_slice(),
            lanes,
            done,
            invalid,
        })
    }

    fn at(&self, index: usize) -> BlockId {
        self.steps.get(index).copied().unwrap_or(self.done)
    }

    fn after_resume(&self, stage: usize) -> Result<BlockId, &'static str> {
        if stage + 1 == self.lanes.len() {
            Ok(self.invalid)
        } else {
            Ok(BlockId(index(stage)? + 2))
        }
    }
}

pub(super) struct Evidence {
    layout: Layout,
    stores: Box<[u32]>,
    unwind: Option<Box<exceptional::Evidence>>,
}

pub(super) fn generate_abort(
    facts: &mut Declarations,
    body: &mut Body,
    entry: &Entry,
    guards: FutureGuards,
    context: ProjectionId,
    program: &Program,
    schedule: &Schedule,
) -> Result<Evidence, &'static str> {
    let layout = Layout::new(schedule, program.stages.len(), false)?;
    facts.charge_caller_inputs(
        layout.invalid.0 as usize,
        (layout.invalid.0 as usize).saturating_mul(1024),
    )?;
    facts.prepare_opaque_storage()?;
    let mut emit = Emit {
        body,
        start: 0,
        owned_result: false,
    };
    let (codes, pending) = dispatch(
        &mut emit,
        context,
        &program.stages,
        layout.at(0),
        layout.invalid,
        Some(program.capture_field),
        |i| layout.lanes[i as usize].poll,
    )?;
    let mut needs = crate::types::destruction::NeedsDrop::sparse_ordinary(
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
            Step::Child(ordinal) => {
                let stage = &program.stages[ordinal];
                let owned = async_region_inventory(facts, &mut needs, stage)?;
                stores[ordinal] = child_constructor(&mut emit, stage, codes.running, owned)?;
                let lane = layout.lanes[ordinal];
                emit.block(Terminator::Jump(lane.poll))?;
                abort_poll(
                    facts,
                    &mut emit,
                    entry,
                    stage,
                    context,
                    (after, lane.pending),
                )?;
                emit.state(pending[ordinal]);
                finish_state(&mut emit, entry.result, entry.pending, false)?;
            }
            Step::Sync { group, index } => {
                let (capture, steps) = program.sync_group(group)?;
                emit.state(codes.running);
                capture.take(&mut emit);
                execute_sync(&mut emit, capture.root, &steps[index..=index])?;
                capture.save(&mut emit);
                emit.block(Terminator::Jump(after))?;
            }
            step => emit_transfer(&mut emit, schedule, &layout, after, step)?,
        }
    }
    emit.state(codes.returned);
    finish_state(&mut emit, entry.result, entry.ready, true)?;
    crate::body::coroutines::invalid_poll::append_with_ready(
        facts,
        emit.body,
        codes.state,
        codes.returned,
        guards,
        Some(entry.ready),
    )?;
    Ok(Evidence {
        layout,
        stores: stores.into_boxed_slice(),
        unwind: None,
    })
}

fn emit_transfer(
    emit: &mut Emit<'_>,
    schedule: &Schedule,
    layout: &Layout,
    after: BlockId,
    step: Step,
) -> Result<(), &'static str> {
    let transfer = match step {
        Step::Test {
            path,
            variant,
            otherwise,
        } => {
            let place = project_path(emit, schedule.root, &schedule.paths[path]);
            let condition = emit.value(
                BOOL,
                Rvalue::IsVariant {
                    place: Place::Projection(place),
                    variant,
                },
            )?;
            Terminator::Branch {
                condition,
                yes: after,
                no: layout.at(otherwise),
            }
        }
        Step::Jump(target) => Terminator::Jump(layout.at(target)),
        Step::Invalid => Terminator::Unreachable,
        Step::Child(_) | Step::Sync { .. } => {
            return Err("a selected cleanup call requires its ordered operation");
        }
    };
    emit.block(transfer)
}

impl Evidence {
    pub(super) fn initializes(
        &self,
        body: &Body,
        field: ProjectionId,
        child: usize,
        block: BlockId,
        before: u32,
    ) -> bool {
        self.layout
            .lanes
            .get(child)
            .is_some_and(|lane| lane.init == block)
            && self.stores.get(child) == Some(&before)
            && matches!(body.statements.get(before as usize).map(|row| row.action),
                Some(Action::Store { place: Place::Projection(at), .. }) if at == field)
    }

    pub(super) fn validate(
        &self,
        types: &Store,
        body: &Body,
        witness: &super::Evidence,
        guards: FutureGuards,
    ) -> Result<(), &'static str> {
        let schedule = witness
            .program
            .selection
            .as_ref()
            .ok_or("missing actual variant selection")?;
        let layout = &self.layout;
        let state = super::checked_state(body, 5, |value| {
            matches!(value, Rvalue::Read(Place::Projection(super::super::STATE)))
        })?;
        let first = require_branch(body, BlockId(0), layout.at(0), BlockId(1))?;
        require_state_test(body, first, state, 0)?;
        if self.stores.len() != witness.program.stages.len() {
            return Err("selected cleanup lost a checked initializer");
        }
        for (i, (stage, &store)) in witness.program.stages.iter().zip(&self.stores).enumerate() {
            let lane = layout.lanes[i];
            let tag = index(i)?;
            let resume =
                require_branch(body, BlockId(tag + 1), lane.poll, layout.after_resume(i)?)?;
            require_state_test(body, resume, state, u128::from(tag + 3))?;
            if self.unwind.is_some() {
                super::unwind::require_child(
                    types,
                    body,
                    witness,
                    stage,
                    exceptional::unwind_lane(lane),
                    lane.after,
                    store,
                )?;
                require_state_write(body, lane.pending, u128::from(tag + 3))?;
                require_return(body, lane.pending, witness.pending)?;
            } else {
                require_abort_child(types, body, witness, lane, (tag, stage, store), &[])?;
            }
        }
        if let Some(unwind) = &self.unwind {
            unwind.require(body)?;
        }
        self.require_steps(types, body, witness, schedule)?;
        require_state_write(body, layout.done, 2)?;
        require_return(body, layout.done, witness.ready)?;
        let returned = super::checked_state(body, 8, |value| super::code(body, value) == Some(2))?;
        crate::body::coroutines::invalid_poll::validate_with_ready(
            types,
            body,
            layout.invalid.0,
            state,
            returned,
            guards,
            Some(witness.ready),
        )
    }

    fn require_steps(
        &self,
        types: &Store,
        body: &Body,
        witness: &super::Evidence,
        schedule: &Schedule,
    ) -> Result<(), &'static str> {
        let mut expected_parks = Vec::new();
        for (i, &step) in schedule.steps.iter().enumerate() {
            let at = self.layout.at(i);
            let after = self.layout.at(i + 1);
            let expected = match step {
                Step::Child(child) => {
                    expected_parks.push(witness.program.stages[child].capture.local);
                    continue;
                }
                Step::Sync { group, index } => {
                    let (capture, calls) = witness.program.sync_group(group)?;
                    require_sync_calls(body, at, &calls[index..=index], None)?;
                    if self.unwind.is_some() {
                        if !matches!(body.blocks.get(at.0 as usize).map(|row| row.terminator),
                            Some(Terminator::Unwind { normal, .. }) if normal == after)
                        {
                            return Err("variant cleanup changed a synchronous unwind successor");
                        }
                        continue;
                    }
                    require_capture(types, body, witness, capture)?;
                    expected_parks.push(capture.local);
                    Terminator::Jump(after)
                }
                Step::Test {
                    path,
                    variant,
                    otherwise,
                } => {
                    let no = self.layout.at(otherwise);
                    let condition = require_branch(body, at, after, no)?;
                    let place = schedule.paths[path]
                        .last()
                        .copied()
                        .unwrap_or(schedule.root);
                    if !matches!(body.values.get(condition.0 as usize).map(|row| row.kind),
                        Some(Rvalue::IsVariant { place: Place::Projection(actual), variant: selected })
                            if actual == place && selected == variant)
                    {
                        return Err("variant cleanup changed its checked discriminant");
                    }
                    continue;
                }
                Step::Jump(target) => Terminator::Jump(self.layout.at(target)),
                Step::Invalid => Terminator::Unreachable,
            };
            if body.blocks.get(at.0 as usize).map(|row| row.terminator) != Some(expected) {
                return Err("variant cleanup changed its checked continuation");
            }
        }
        let parked = body.statements.iter().filter_map(|row| match row.action {
            Action::FutureSave { projection, source }
                if projection == witness.program.capture_field =>
            {
                Some(source)
            }
            _ => None,
        });
        if !parked.eq(expected_parks) {
            return Err("variant cleanup changed its checked capture returns");
        }
        Ok(())
    }
}
