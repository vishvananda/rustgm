//! Backward use liveness for typed locals and values, before loan generation.
pub mod cleanup;
use super::active::Live;
mod components;
mod operands;
mod population;
pub mod suspension;
use super::regions::points::Point;
use crate::{
    body::ir::{Action, BlockId, Body, LocalId, Place, Rvalue, Terminator, ValueId},
    types::{RegionId, Store, TypeId, outlives::LiveRegions, parameters::ParameterId},
};
use population::{Population, State};
use std::collections::VecDeque;

const LIMIT: usize = 32_000_000;

pub struct Analysis {
    pub seeds: Vec<(RegionId, Point)>,
    /// Opaque components retain their own identities, never fabricated lifetimes.
    pub parameter_seeds: Vec<(ParameterId, Point)>,
    pub points: u32,
    pub reachable: Vec<bool>,
    pub steps: usize,
    locations: Vec<(u32, u32, u32)>,
    pub(super) ordered: Option<super::destruction::timeline::Index>,
}
impl Analysis {
    /// Translate a global statement index (or block end) to this CFG's point.
    #[must_use]
    pub fn point_before(&self, block: BlockId, statement: u32) -> Option<Point> {
        if let Some(points) = &self.ordered {
            return points.point(crate::body::storage::Location::At {
                block,
                before: statement,
            });
        }
        let &(start, end, base) = self.locations.get(block.0 as usize)?;
        (start..=end)
            .contains(&statement)
            .then(|| Point(base + statement - start))
    }
}
struct Flow<'a, const SUSPEND: bool = false> {
    body: &'a Body,
    locals: Vec<Option<usize>>,
    values: Vec<Option<usize>>,
    projections: Vec<Option<usize>>,
    entities: Vec<TypeId>,
    predecessors: Vec<usize>,
    starts: Vec<usize>,
    result: Analysis,
}
impl<'a, const SUSPEND: bool> Flow<'a, SUSPEND> {
    fn charge(&mut self, count: usize) -> Result<(), &'static str> {
        self.result.steps = self
            .result
            .steps
            .checked_add(count)
            .filter(|n| *n <= LIMIT)
            .ok_or("value liveness work budget exceeded")?;
        Ok(())
    }
    fn with_entities(
        body: &'a Body,
        mut track: impl FnMut(TypeId) -> Result<bool, &'static str>,
    ) -> Result<Self, &'static str> {
        let count = body
            .locals
            .len()
            .saturating_add(body.values.len())
            .saturating_add(body.projections.len());
        if count > 2_000_000 || body.blocks.is_empty() || body.blocks.len() > 1_000_000 {
            return Err("value liveness index budget exceeded");
        }
        let mut flow = Self {
            body,
            locals: Vec::new(),
            values: Vec::new(),
            projections: Vec::new(),
            entities: Vec::new(),
            predecessors: Vec::new(),
            starts: vec![0; body.blocks.len() + 1],
            result: Analysis {
                seeds: Vec::new(),
                parameter_seeds: Vec::new(),
                points: 0,
                reachable: vec![false; body.blocks.len()],
                steps: 0,
                locations: Vec::new(),
                ordered: None,
            },
        };
        for local in &body.locals {
            flow.charge(1)?;
            let entity = track(local.ty)?.then(|| flow.entity(local.ty));
            flow.locals.push(entity);
        }
        for value in &body.values {
            flow.charge(1)?;
            let entity = track(value.ty)?.then(|| flow.entity(value.ty));
            flow.values.push(entity);
        }
        for projection in &body.projections {
            flow.charge(1)?;
            let entity = if SUSPEND {
                Some(flow.entity(projection.ty))
            } else {
                flow.place(projection.base)?
            };
            flow.projections.push(entity);
        }
        flow.index_cfg()?;
        Ok(flow)
    }
    fn entity(&mut self, ty: TypeId) -> usize {
        let id = self.entities.len();
        self.entities.push(ty);
        id
    }
    fn index_cfg(&mut self) -> Result<(), &'static str> {
        for block in &self.body.blocks {
            self.charge(1)?;
            if block.start > block.end || block.end as usize > self.body.statements.len() {
                return Err("invalid value liveness block range");
            }
            let base = self.result.points;
            self.result.points = base
                .checked_add(block.end - block.start)
                .and_then(|n| n.checked_add(1))
                .filter(|n| *n <= 4_000_000)
                .ok_or("too many value liveness points")?;
            self.result.locations.push((block.start, block.end, base));
            for next in Self::successors(block.terminator).into_iter().flatten() {
                let slot = self
                    .starts
                    .get_mut(next.0 as usize + 1)
                    .ok_or("invalid value liveness successor")?;
                *slot += 1;
            }
        }
        for i in 1..self.starts.len() {
            self.starts[i] += self.starts[i - 1];
        }
        self.predecessors
            .resize(*self.starts.last().ok_or("missing liveness edge count")?, 0);
        let mut next = self.starts.clone();
        for (index, block) in self.body.blocks.iter().enumerate() {
            for child in Self::successors(block.terminator).into_iter().flatten() {
                let at = &mut next[child.0 as usize];
                self.predecessors[*at] = index;
                *at += 1;
            }
        }
        let mut work = vec![0];
        self.result.reachable[0] = true;
        while let Some(index) = work.pop() {
            self.charge(1)?;
            for next in Self::successors(self.body.blocks[index].terminator)
                .into_iter()
                .flatten()
            {
                let index = next.0 as usize;
                if !self.result.reachable[index] {
                    self.result.reachable[index] = true;
                    work.push(index);
                }
            }
        }
        Ok(())
    }
    fn successors(terminator: Terminator) -> [Option<BlockId>; 2] {
        if SUSPEND && let Terminator::FalseEdge { real, .. } = terminator {
            return [Some(real), None];
        }
        successors(terminator)
    }
    fn place(&self, place: Place) -> Result<Option<usize>, &'static str> {
        match place {
            Place::Local(id) => self.locals.get(id.0 as usize).copied(),
            Place::Temporary(id) => self.values.get(id.0 as usize).copied(),
            Place::Projection(id) => self.projections.get(id.0 as usize).copied(),
            Place::Static(_) => Some(None),
        }
        .ok_or("invalid value liveness place")
    }
    fn use_value(&self, id: ValueId, live: &mut impl State) -> Result<(), &'static str> {
        mark(
            *self.values.get(id.0 as usize).ok_or("invalid live value")?,
            live,
            true,
        )?;
        Ok(())
    }
    fn use_place(&self, place: Place, live: &mut impl State) -> Result<(), &'static str> {
        mark(self.place(place)?, live, true)?;
        Ok(())
    }
    fn local(&self, id: LocalId, live: &mut impl State, used: bool) -> Result<(), &'static str> {
        mark(
            *self.locals.get(id.0 as usize).ok_or("invalid live local")?,
            live,
            used,
        )?;
        Ok(())
    }
    fn value(&mut self, id: ValueId, live: &mut impl State) -> Result<(), &'static str> {
        let value = self
            .body
            .values
            .get(id.0 as usize)
            .ok_or("invalid liveness value operation")?;
        mark(self.values[id.0 as usize], live, false)?;
        match value.kind {
            Rvalue::Assembly { instruction, .. } => {
                crate::body::assembly::instruction(self.body, instruction)?;
            }
            Rvalue::AssemblyOutput { effect, operand } => {
                crate::body::assembly::output(self.body, effect, operand, value.ty)?;
            }
            _ => {}
        }

        match value.kind {
            Rvalue::Read(place)
            | Rvalue::Address(place)
            | Rvalue::Borrow { place, .. }
            | Rvalue::Reborrow { place, .. }
            | Rvalue::Length(place)
            | Rvalue::TextEquals { place, .. }
            | Rvalue::IsVariant { place, .. }
            | Rvalue::Validate(place) => self.use_place(place, live)?,
            Rvalue::Assembly {
                arguments: fields, ..
            }
            | Rvalue::Aggregate { fields, .. }
            | Rvalue::Generator { inputs: fields, .. }
            | Rvalue::Intrinsic {
                arguments: fields, ..
            }
            | Rvalue::Invoke {
                arguments: fields, ..
            }
            | Rvalue::Call {
                arguments: fields, ..
            } => {
                let values = self
                    .body
                    .arguments
                    .get(fields.start as usize..fields.end as usize)
                    .ok_or("invalid liveness value operands")?;
                self.charge(values.len())?;
                for &value in values {
                    self.use_value(value, live)?;
                }
                if let Rvalue::Call { callee, .. } = value.kind {
                    self.use_value(callee, live)?;
                }
            }
            Rvalue::Await { future, poll, .. } => {
                self.use_value(future, live)?;
                self.use_value(poll, live)?;
            }
            Rvalue::AssemblyOutput { effect: value, .. }
            | Rvalue::Reify(value)
            | Rvalue::Union { value, .. }
            | Rvalue::Yield { value }
            | Rvalue::Constrain(value)
            | Rvalue::Unsize { value, .. }
            | Rvalue::Repeat { value, .. }
            | Rvalue::Unary { operand: value, .. }
            | Rvalue::Cast { operand: value, .. } => self.use_value(value, live)?,
            Rvalue::Binary { left, right, .. } => {
                self.use_value(left, live)?;
                self.use_value(right, live)?;
            }
            Rvalue::Unit
            | Rvalue::Scalar(_)
            | Rvalue::Text(_)
            | Rvalue::Constant(_)
            | Rvalue::AssociatedConstant(_)
            | Rvalue::SourceAssociated(_)
            | Rvalue::InlineConstant(_)
            | Rvalue::InlineInstance(_)
            | Rvalue::ConstArgument(_)
            | Rvalue::Function(_) => {}
        }
        Ok(())
    }
    fn action(&mut self, action: Action, live: &mut impl State) -> Result<(), &'static str> {
        self.charge(1)?;
        match action {
            Action::FutureTake { projection, target } => {
                self.local(target, live, false)?;
                self.use_place(Place::Projection(projection), live)?;
            }
            Action::FutureSave { projection, source }
            | Action::FutureAnchor { projection, source } => {
                self.local(source, live, true)?;
                self.use_place(Place::Projection(projection), live)?;
            }
            Action::FutureFlag { flag, .. } => self.use_place(Place::Projection(flag), live)?,
            Action::FutureHole {
                projection, flag, ..
            } => {
                self.use_place(Place::Projection(projection), live)?;
                if let Some(flag) = flag {
                    self.use_place(Place::Projection(flag.projection()), live)?;
                }
            }
            Action::FutureDrop(projection) | Action::FutureDropIf { projection, .. } => {
                self.use_place(Place::Projection(projection), live)?;
                if let Action::FutureDropIf { flag, .. } = action {
                    self.use_place(Place::Projection(flag), live)?;
                }
            }
            Action::CheckInitialized(place) | Action::Mention(place) => {
                self.use_place(place, live)?;
            }
            Action::Evaluate(id) => self.value(id, live)?,
            Action::Store { place, value } => {
                if let Place::Local(id) = place {
                    self.local(id, live, false)?;
                } else {
                    self.use_place(place, live)?;
                }
                self.use_value(value, live)?;
            }
            Action::BindView { view, place } => {
                self.local(view, live, false)?;
                self.use_place(place, live)?;
            }
            Action::StorageLive(id) | Action::StorageDead(id) => self.local(id, live, false)?,
            Action::StorageEnd { first, last } => {
                for id in self.body.storage_range(first, last) {
                    self.charge(1)?;
                    self.local(id?, live, false)?;
                }
            }
            Action::Project(id) if SUSPEND => self.project(id, live)?,
            Action::Select { projection, anchor } if SUSPEND => {
                mark(self.place(Place::Projection(projection))?, live, false)?;
                self.use_place(anchor, live)?;
            }
            Action::Project(id) | Action::Select { projection: id, .. } => {
                self.use_place(Place::Projection(id), live)?;
            }
            Action::GuardUse(id) => {
                let guard = self
                    .body
                    .guards
                    .get(id.0 as usize)
                    .ok_or("invalid live guard")?;
                // The guard decision still depends on the tested places.
                // Keep the references used to reach them live across the
                // guard, including a reborrow through a different local.
                for index in guard.tested_start..guard.tested_end {
                    self.charge(1)?;
                    self.use_place(self.body.guard_places[index as usize], live)?;
                }
                for local in guard.views_start..guard.views_end {
                    self.charge(1)?;
                    self.local(LocalId(local), live, true)?;
                }
            }
            Action::GuardStart(_) => {}
        }
        Ok(())
    }
    fn exit(
        &mut self,
        block: usize,
        incoming: &[u64],
        live: &mut Live,
    ) -> Result<(), &'static str> {
        self.charge(live.len().saturating_mul(6).saturating_add(1))?;
        live.clear();
        let terminator = self.body.blocks[block].terminator;
        for next in Self::successors(terminator).into_iter().flatten() {
            let start = next.0 as usize * live.len();
            live.union(&incoming[start..start + live.len()]);
        }
        if let Terminator::Return(value)
        | Terminator::Branch {
            condition: value, ..
        } = terminator
        {
            self.use_value(value, live)?;
        }
        Ok(())
    }
    fn solve(&mut self) -> Result<(Vec<u64>, Live), &'static str> {
        let words = self.entities.len().div_ceil(64);
        let count = words
            .checked_mul(self.body.blocks.len())
            .filter(|n| *n <= 8_000_000)
            .ok_or("value liveness states exceed 64 MB budget")?;
        let mut incoming = vec![0; count];
        let mut live = Live::new(words);
        let mut queued = self.result.reachable.clone();
        let mut work: VecDeque<_> = (0..self.body.blocks.len())
            .rev()
            .filter(|i| queued[*i])
            .collect();
        while let Some(block) = work.pop_front() {
            queued[block] = false;
            self.exit(block, &incoming, &mut live)?;
            for statement in self.body.statements(&self.body.blocks[block]).iter().rev() {
                self.action(statement.action, &mut live)?;
            }
            self.charge(words)?;
            let target = &mut incoming[block * words..(block + 1) * words];
            if target != live.words() {
                target.copy_from_slice(live.words());
                self.charge(self.starts[block + 1] - self.starts[block])?;
                for &parent in &self.predecessors[self.starts[block]..self.starts[block + 1]] {
                    if self.result.reachable[parent] && !queued[parent] {
                        queued[parent] = true;
                        work.push_back(parent);
                    }
                }
            }
        }
        Ok((incoming, live))
    }
    fn components(
        &mut self,
        types: &Store,
        regions: &mut LiveRegions,
    ) -> Result<components::Components, &'static str> {
        let mut builder = components::Builder::default();
        for &ty in &self.entities {
            let key = components::Key::Value(ty);
            let set = if let Some(set) = builder.get(key) {
                set
            } else {
                let set = builder.intern(regions.use_requirements(types, ty)?)?;
                builder.remember(key, set)?;
                set
            };
            builder.entity(set)?;
        }
        self.charge(builder.steps)?;
        Ok(builder.finish())
    }
    fn borrow_entity(&self, action: Action) -> Option<usize> {
        if let Action::Evaluate(id) = action
            && matches!(
                self.body.values[id.0 as usize].kind,
                Rvalue::Borrow { .. } | Rvalue::Reborrow { .. }
            )
        {
            self.values[id.0 as usize]
        } else {
            None
        }
    }
}
impl<'a> Flow<'a> {
    fn new(body: &'a Body, types: &Store, regions: &mut LiveRegions) -> Result<Self, &'static str> {
        Self::with_entities(body, |ty| {
            let parts = regions.use_requirements(types, ty)?;
            Ok(!parts.regions.is_empty() || !parts.parameters.is_empty())
        })
    }
}
fn mark(entity: Option<usize>, live: &mut impl State, used: bool) -> Result<(), &'static str> {
    if let Some(id) = entity {
        live.mark(id, used)?;
    }
    Ok(())
}

fn successors(terminator: Terminator) -> [Option<BlockId>; 2] {
    match terminator {
        Terminator::Jump(next) => [Some(next), None],
        Terminator::Branch { yes, no, .. }
        | Terminator::FalseEdge {
            real: yes,
            imaginary: no,
        }
        | Terminator::Unwind {
            normal: yes,
            cleanup: no,
        }
        | Terminator::UnwindCleanup {
            normal: yes,
            cleanup: no,
            ..
        } => [Some(yes), Some(no)],
        Terminator::Return(_)
        | Terminator::Unreachable
        | Terminator::Panic
        | Terminator::Resume => [None, None],
    }
}
/// Compute use-point seeds, including imaginary edges, without proving loans or
/// destructor uses. A later loan pass combines these with the proved type graph.
///
/// # Errors
/// Rejects malformed CFG/type identities and bounded-dataflow exhaustion.
pub fn analyze(
    types: &Store,
    regions: &mut LiveRegions,
    body: &Body,
) -> Result<Analysis, &'static str> {
    if body.assembly.is_some() {
        crate::body::assembly::validate(body)?;
    }
    let mut flow = Flow::new(body, types, regions)?;
    let (incoming, mut live) = flow.solve()?;
    let components = flow.components(types, regions)?;
    let mut population = Population::new(&components);
    for (block, data) in body.blocks.iter().enumerate() {
        if !flow.result.reachable[block] {
            continue;
        }
        let base = flow.result.locations[block].2;
        flow.exit(block, &incoming, &mut live)?;
        population.reset(&live)?;
        population.seed(&mut flow.result, Point(base + data.end - data.start), None)?;
        flow.charge(population.take_steps())?;
        for at in (data.start..data.end).rev() {
            let action = body.statements[at as usize].action;
            flow.action(action, &mut population)?;
            let point = Point(base + at - data.start);
            let borrow = flow.borrow_entity(action);
            population.seed(&mut flow.result, point, borrow)?;
            flow.charge(population.take_steps())?;
        }
    }
    Ok(flow.result)
}
