mod guards;
mod paths;

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::ops::Range;

use super::super::{
    Graph, RegionCoercion, RegionFact, RegionOrigin, Result as TypeResult, TypedCrate,
    aggregates::Aggregates,
    attributes::MoveDiagnostics,
    layout::{GuardLayouts, Layouts},
};
use super::{
    Block, BlockId, Body, Instruction, Local, LocalId, LocalRole, Model, Place, ProjectionKind,
    ReadKind, Rvalue, Site, SliceProjection, Terminator, Types, ValueId,
};
pub(crate) use paths::Ownership;
pub(super) use paths::{Access, Bits, Paths, Root};
use paths::{Inspection, Origin, UnionAccess};

const MAX_CELLS: usize = 4_000_000;
const MAX_STEPS: usize = 32_000_000;
const NO_POSITION: u32 = u32::MAX;

pub(super) struct Issue {
    pub(super) site: Site,
    pub(super) message: &'static str,
    pub(super) moved: Option<Place>,
}

type Check = Result<Option<(u32, Issue)>, &'static str>;

#[derive(Default)]
pub(in crate::names::types) struct Orders {
    blocks: Vec<BlockId>,
    ends: Vec<u32>,
}

impl Orders {
    pub(super) fn append_real(&mut self, blocks: &[BlockId]) {
        self.blocks.extend_from_slice(blocks);
        self.ends.push(self.blocks.len().try_into().unwrap());
    }

    pub(super) fn storage(&self) -> usize {
        std::mem::size_of_val(self.blocks.as_slice()) + std::mem::size_of_val(self.ends.as_slice())
    }

    pub(super) fn get(&self, index: usize) -> &[BlockId] {
        let start = index.checked_sub(1).map_or(0, |prev| self.ends[prev]);
        &self.blocks[start as usize..self.ends[index] as usize]
    }

    pub(super) fn last(&self) -> &[BlockId] {
        self.get(self.ends.len() - 1)
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct Cell {
    initialized: u64,
    written: u64,
}

#[derive(Clone, Copy, Default)]
struct LocalState {
    bit: Option<NonZeroU32>,
    nearest: Option<LocalId>,
}

#[derive(Default)]
pub(super) struct Traversal {
    dfs: Vec<(BlockId, bool)>,
    positions: Vec<u32>,
}

#[derive(Default)]
struct Verifier {
    traversal: Traversal,
    layout: Vec<LocalState>,
    entries: Vec<Cell>,
    reached: Vec<bool>,
    queued: Vec<bool>,
    work: VecDeque<BlockId>,
    state: Vec<Cell>,
    view_move: Option<(u32, Issue)>,
}

pub(super) struct Inspector<'a> {
    checks: Checks<'a>,
    inspection: Inspection,
    order: Vec<BlockId>,
    result: TypeResult<()>,
}

impl<'a> Inspector<'a> {
    pub(super) fn new(graph: &'a Graph, typed: &'a TypedCrate) -> Self {
        // A fresh inferred binding carries the input value's reference
        // shape. Ownership can classify that transfer without proving an
        // explicit region relationship or permitting access to its referent.
        let obligation = typed.regions.iter().find_map(|fact| match *fact {
            RegionFact::Variable {
                origin: RegionOrigin::LocalInput,
                ..
            }
            | RegionFact::Coercion {
                kind: RegionCoercion::LocalInput,
                ..
            }
            | RegionFact::ClosureCapture { .. } => None,
            RegionFact::Equal { body, .. }
            | RegionFact::AliasEqual { body, .. }
            | RegionFact::ClosureInput { body, .. }
            | RegionFact::ClosureArgument { body, .. }
            | RegionFact::ClosureReceiver { body, .. } => Some(body),
            RegionFact::Variable { source, .. }
            | RegionFact::Coercion { source, .. }
            | RegionFact::FamilyRegion { source, .. }
            | RegionFact::FamilyType { source, .. }
            | RegionFact::DiscardedRepeat { source, .. } => Some(source),
        });
        Self {
            checks: Checks::new(graph, typed, None),
            inspection: Inspection::default(),
            order: Vec::new(),
            result: obligation.map_or(Ok(()), |site| {
                Err(graph.type_diagnostic(site, "region obligations require a later assignment"))
            }),
        }
    }

    pub(super) fn body(&mut self, model: &Model) -> TypeResult<()> {
        let graph = self.checks.graph;
        // Reference operations take precedence across the crate. Continue
        // building bodies after recording the first ownership failure.
        if let Some(site) = model.reference_operation {
            return Err(
                graph.type_diagnostic(site, "reference operations require a later assignment")
            );
        }
        if self.result.is_ok() {
            self.result = self.record(model, model.bodies.last().unwrap());
            if self.result.is_err() {
                self.inspection = Inspection::default();
            }
        }
        Ok(())
    }

    fn record(&mut self, model: &Model, body: &Body) -> TypeResult<()> {
        self.order.clear();
        let checks = &mut self.checks;
        checks.body(model, body, &mut self.order)?;
        if self.order.is_empty() {
            checks
                .work
                .verifier
                .traversal
                .order(model.blocks(body), &mut self.order, true);
        }
        self.inspection
            .record(
                &mut checks.work.paths,
                model,
                (checks.types, checks.aggregates),
                body,
                &self.order,
            )
            .map_err(|message| checks.graph.type_diagnostic(body.source, message))
    }

    pub(super) fn finish(self) -> TypeResult<Ownership> {
        self.result?;
        Ok(self.inspection.ownership)
    }
}

#[derive(Default)]
pub(super) struct CheckWork {
    verifier: Verifier,
    paths: Paths,
    guards: guards::Protection,
    drop_projections: Option<Vec<bool>>,
}

pub(super) struct Checks<'a> {
    graph: &'a Graph,
    types: &'a Types,
    aggregates: &'a Aggregates,
    move_diagnostics: Option<&'a MoveDiagnostics>,
    layouts: GuardLayouts<'a>,
    work: CheckWork,
    borrow_profile: bool,
}

impl<'a> Checks<'a> {
    pub(super) fn new(
        graph: &'a Graph,
        typed: &'a TypedCrate,
        layouts: Option<&'a Layouts>,
    ) -> Self {
        let mut layouts_query = GuardLayouts::default();
        layouts_query.ready = layouts;
        Self {
            graph,
            types: &typed.types,
            aggregates: &typed.aggregates,
            move_diagnostics: typed.move_diagnostics.as_deref(),
            layouts: layouts_query,
            work: CheckWork::default(),
            borrow_profile: false,
        }
    }

    pub(super) fn reuse(mut self, work: CheckWork) -> Self {
        self.work = work;
        self
    }

    pub(super) fn into_work(self) -> CheckWork {
        self.work
    }

    pub(super) fn enable_borrow_checks(&mut self) {
        self.borrow_profile = true;
    }

    pub(super) fn enable_destructor_checks(&mut self) {
        if !self.aggregates.destructors.is_empty() {
            self.work.drop_projections.get_or_insert_with(Vec::new);
        }
    }

    pub(super) fn real_order(&mut self, model: &Model, body: &Body, order: &mut Vec<BlockId>) {
        order.clear();
        self.work
            .verifier
            .traversal
            .order(model.blocks(body), order, false);
    }

    pub(super) fn move_paths(&self) -> &Paths {
        &self.work.paths
    }

    pub(super) fn check_guard_aliases(&mut self) -> TypeResult<()> {
        match self.work.guards.alias_issue.take() {
            Some(issue) => Err(self.graph.type_diagnostic(issue.site, issue.message)),
            None => Ok(()),
        }
    }

    pub(super) fn keep_body(&mut self, model: &Model, orders: &mut Orders) -> TypeResult<()> {
        let body = model.bodies.last().unwrap();
        let start = orders.blocks.len();
        self.body(model, body, &mut orders.blocks)?;
        if body.has(Body::IMAGINARY) {
            orders.blocks.truncate(start);
            self.work
                .verifier
                .traversal
                .order(model.blocks(body), &mut orders.blocks, false);
        }
        orders.ends.push(orders.blocks.len().try_into().unwrap());
        Ok(())
    }

    pub(super) fn body(
        &mut self,
        model: &Model,
        body: &Body,
        order: &mut Vec<BlockId>,
    ) -> TypeResult<()> {
        self.work.guards.alias_issue = None;
        let report = |message| self.graph.type_diagnostic(body.source, message);
        if let Some(protected) = &mut self.work.drop_projections {
            protected.clear();
            if body.has(Body::MOVES) {
                for projection in &model.projections[body.projections.indices()] {
                    let parent = match projection.base {
                        Place::Projection(parent) => protected[parent.index()],
                        _ => false,
                    };
                    let forbidden = match projection.kind {
                        ProjectionKind::Field { owner, .. } => {
                            parent
                                || matches!(
                                    self.types.get(owner),
                                    crate::names::types::store::Shape::Aggregate(_, nominal, _, _)
                                        if self.aggregates.destructors.contains_key(&nominal)
                                )
                        }
                        ProjectionKind::Dereference { .. } => false,
                        _ => parent,
                    };
                    protected.push(forbidden);
                }
            }
        }
        let track_moves = body.has(Body::MOVES)
            && self.move_diagnostics.is_some_and(|diagnostics| {
                model
                    .locals(body)
                    .iter()
                    .map(|local| local.ty)
                    .chain(
                        model.projections[body.projections.indices()]
                            .iter()
                            .map(|place| place.ty),
                    )
                    .chain(
                        model.values[body.values.indices()]
                            .iter()
                            .map(|value| value.ty),
                    )
                    .any(|ty| diagnostics.attached(self.graph, self.types, ty))
            });
        let mut issue = self
            .work
            .verifier
            .verify(
                (model, self.graph),
                (self.types, self.aggregates),
                body,
                &mut self.work.paths,
                order,
                self.borrow_profile,
                self.work.drop_projections.as_deref().unwrap_or_default(),
                track_moves,
            )
            .map_err(report)?;
        if !model.guard_range(body).is_empty() {
            let guard_issue = self
                .work
                .guards
                .verify(
                    model,
                    self.types,
                    self.aggregates,
                    body,
                    &self.work.paths,
                    self.borrow_profile,
                    |ty| {
                        self.layouts
                            .alignment(self.graph, self.types, self.aggregates, ty)
                    },
                )
                .map_err(report)??;
            if let Some(guard_issue) = guard_issue
                && issue.as_ref().is_none_or(|issue| guard_issue.0 < issue.0)
            {
                issue = Some(guard_issue);
            }
        }
        if let Some((_, issue)) = issue.or(self.work.verifier.view_move.take()) {
            if let (Some(place), Some(diagnostics)) = (issue.moved, self.move_diagnostics)
                && let Some(message) =
                    self.describe_move(model, body, diagnostics, place, issue.message)
            {
                return Err(self.graph.type_diagnostic(issue.site, message));
            }
            return Err(self.graph.type_diagnostic(issue.site, issue.message));
        }
        Ok(())
    }

    fn describe_move(
        &self,
        model: &Model,
        body: &Body,
        diagnostics: &MoveDiagnostics,
        mut place: Place,
        fallback: &str,
    ) -> Option<String> {
        loop {
            let (ty, parent) = match place {
                Place::Local(local) => (model.locals(body)[local.index()].ty, None),
                Place::Temporary(value) => (model.value(body, value).ty, None),
                Place::Projection(id) => {
                    let projection = model.projection(body, id);
                    (projection.ty, Some(projection.base))
                }
                Place::Static(_) => return None,
            };
            if let Some(message) = diagnostics.render(self.graph, self.types, ty, fallback) {
                return Some(message);
            }
            place = parent?;
        }
    }
}

#[derive(Default)]
pub(super) struct Predecessors {
    offsets: Vec<u32>,
    blocks: Vec<BlockId>,
    cursors: Vec<u32>,
}

impl Predecessors {
    pub(super) fn get(&self, block: BlockId) -> &[BlockId] {
        let start = self.offsets[block.index()] as usize;
        let end = self.offsets[block.index() + 1] as usize;
        &self.blocks[start..end]
    }

    pub(super) fn collect(&mut self, blocks: &[Block], imaginary: bool) {
        self.offsets.clear();
        self.offsets.resize(blocks.len() + 1, 0);
        let successors = |block: &Block| match block.terminator {
            Terminator::FalseEdge(real, _) if !imaginary => [Some(real), None],
            _ => block.terminator.successors(),
        };
        for block in blocks {
            for next in successors(block).into_iter().flatten() {
                self.offsets[next.index() + 1] += 1;
            }
        }
        for index in 1..self.offsets.len() {
            self.offsets[index] += self.offsets[index - 1];
        }
        self.blocks
            .resize(*self.offsets.last().unwrap() as usize, BlockId::new(0));
        self.cursors.clear();
        self.cursors
            .extend_from_slice(&self.offsets[..blocks.len()]);
        for (index, block) in blocks.iter().enumerate() {
            for next in successors(block).into_iter().flatten() {
                let cursor = &mut self.cursors[next.index()];
                self.blocks[*cursor as usize] = BlockId::new(index);
                *cursor += 1;
            }
        }
    }
}
impl Traversal {
    pub(super) fn order(&mut self, blocks: &[Block], output: &mut Vec<BlockId>, imaginary: bool) {
        self.order_with(blocks, output, |terminator| match terminator {
            Terminator::FalseEdge(real, _) if !imaginary => [Some(real), None],
            _ => terminator.successors(),
        });
    }

    pub(super) fn order_with(
        &mut self,
        blocks: &[Block],
        output: &mut Vec<BlockId>,
        successors: impl Fn(Terminator) -> [Option<BlockId>; 2],
    ) {
        let entry = BlockId::new(0);
        if blocks[0].terminator.successors()[0].is_none() {
            output.push(entry);
            return;
        }
        self.positions.clear();
        self.positions.resize(blocks.len(), NO_POSITION);
        let start = output.len();
        self.dfs.push((entry, false));
        while let Some((block, done)) = self.dfs.pop() {
            if done {
                output.push(block);
            } else if self.positions[block.index()] == NO_POSITION {
                self.positions[block.index()] = 0;
                self.dfs.push((block, true));
                for next in successors(blocks[block.index()].terminator)
                    .into_iter()
                    .rev()
                    .flatten()
                {
                    self.dfs.push((next, false));
                }
            }
        }
        output[start..].reverse();
    }

    fn index(&mut self, order: &[BlockId]) {
        for (position, block) in order.iter().enumerate() {
            self.positions[block.index()] = position.try_into().unwrap();
        }
    }
}

impl Verifier {
    fn layout(&mut self, model: &Model, body: &Body, paths: &mut Paths) -> usize {
        let locals = model.locals(body);
        // Parameters and initialized bindings are always initialized once
        // their lifetime begins. An immutable one can fail only if there
        // is also an explicit assignment. A binding's own store completes
        // before user code can access it.
        let needs_state = |paths: &Paths, index: usize, local: &Local| {
            let declared = matches!(
                local.role,
                LocalRole::Parameter(_)
                    | LocalRole::Binding { initialized: true }
                    | LocalRole::PatternChoice
                    | LocalRole::GuardView(_)
            );
            !declared
                || (!local.mutable && local.assigned)
                || body.has(Body::MOVES) && paths.span(Root::Local(LocalId::new(index))).is_some()
        };
        let first = locals
            .iter()
            .enumerate()
            .position(|(index, local)| needs_state(paths, index, local));
        if first.is_none() && !body.has(Body::MOVES) {
            return 0;
        }
        let first = first.unwrap_or(locals.len());
        let mut count = 0u32;
        self.layout.clear();
        self.layout.resize(first, LocalState::default());
        for (index, local) in locals.iter().enumerate().skip(first) {
            let state = if needs_state(paths, index, local) {
                let bit = NonZeroU32::new(count + 1);
                let root = Root::Local(LocalId::new(index));
                if !body.has(Body::MOVES) || !paths.allocate(root, &mut count) {
                    count += 1;
                }
                LocalState {
                    bit,
                    nearest: Some(LocalId::new(index)),
                }
            } else {
                LocalState {
                    bit: None,
                    nearest: local
                        .storage_parent
                        .and_then(|p| self.layout[p.index()].nearest),
                }
            };
            self.layout.push(state);
        }
        if body.has(Body::MOVES) {
            paths.allocate_temporaries(&mut count);
            paths.finish();
        }
        (count as usize).div_ceil(64)
    }

    fn row(&self, position: usize) -> Range<usize> {
        let words = self.state.len();
        let start = position * words;
        start..start + words
    }

    fn reset_cells(&mut self, words: usize, entries: usize) {
        self.state.clear();
        self.entries.clear();
        if self.state.capacity().max(words) + self.entries.capacity().max(entries) > MAX_CELLS {
            self.state.shrink_to(words);
            self.entries.shrink_to(entries);
        }
        // Both buffers can be reused across bodies. Exact reservation keeps
        // geometric over-allocation from exceeding the shared cell budget.
        self.state.reserve_exact(words);
        self.entries.reserve_exact(entries);
        self.state.resize(words, Cell::default());
        self.entries.resize(entries, Cell::default());
    }

    fn verify(
        &mut self,
        (model, graph): (&Model, &Graph),
        (types, aggregates): (&Types, &Aggregates),
        body: &Body,
        paths: &mut Paths,
        orders: &mut Vec<BlockId>,
        borrow_profile: bool,
        drop_projections: &[bool],
        track_moves: bool,
    ) -> Check {
        self.view_move = None;
        paths.gather(model, types, aggregates, body)?;
        let words = self.layout(model, body, paths);
        if words == 0 && !body.has(Body::MOVES) {
            return Ok(None);
        }
        let mut transfer = Transfer {
            model,
            graph,
            body,
            paths,
            budget: Budget(MAX_STEPS),
            view_move: None,
            borrow_profile,
            drop_projections,
            move_words: if track_moves && body.has(Body::MOVES) {
                words
            } else {
                0
            },
            moved: None,
        };
        let words = words + transfer.move_words;
        let blocks = model.blocks(body);
        let isolated = blocks[0].terminator.successors()[0].is_none();
        let start = orders.len();
        if !isolated {
            self.traversal.order(blocks, orders, true);
        }
        let order = &orders[start..];
        let rows = if isolated { 1 } else { order.len() + 1 };
        let cells = rows
            .checked_mul(words)
            .filter(|&cells| cells <= MAX_CELLS)
            .ok_or("scalar initialization state exceeds 4000000 cells")?;
        transfer.budget.charge(cells)?;
        self.reset_cells(words, cells - words);
        if isolated {
            // The isolated entry has no predecessors, hence its initial state
            // has already converged.
            let issue = transfer.run(&blocks[0], &self.layout, &mut self.state, true)?;
            self.view_move = transfer.view_move;
            return Ok(issue);
        }
        self.traversal.index(order);
        self.reached.clear();
        self.reached.resize(order.len(), false);
        self.queued.clear();
        self.queued.resize(order.len(), false);
        self.reached[0] = true;

        // Forward edges in reverse postorder feed the first sweep directly.
        // Only backedges can make that sweep reconsider a previously seen block.
        for &id in order {
            self.propagate(&mut transfer, id, true)?;
        }
        while let Some(id) = self.work.pop_front() {
            self.queued[self.traversal.positions[id.index()] as usize] = false;
            self.propagate(&mut transfer, id, false)?;
        }

        let mut first = None;
        for (position, &id) in order.iter().enumerate() {
            let row = self.row(position);
            transfer.budget.charge(words)?;
            self.state.copy_from_slice(&self.entries[row]);
            if let Some(issue) =
                transfer.run(&blocks[id.index()], &self.layout, &mut self.state, true)?
                && first
                    .as_ref()
                    .is_none_or(|(statement, _)| issue.0 < *statement)
            {
                first = Some(issue);
            }
        }
        self.view_move = transfer.view_move;
        Ok(first)
    }

    fn propagate(
        &mut self,
        transfer: &mut Transfer<'_>,
        id: BlockId,
        first_sweep: bool,
    ) -> Result<(), &'static str> {
        let block = &transfer.model.blocks(transfer.body)[id.index()];
        let successors = block.terminator.successors();
        // Terminal blocks have no outgoing state to propagate.
        if successors[0].is_none() || self.state.is_empty() {
            return Ok(());
        }
        let position = self.traversal.positions[id.index()] as usize;
        debug_assert!(self.reached[position]);
        let words = self.state.len();
        let row = self.row(position);
        transfer.budget.charge(words)?;
        self.state.copy_from_slice(&self.entries[row]);
        transfer.run(block, &self.layout, &mut self.state, false)?;
        for next in successors.into_iter().flatten() {
            transfer.budget.charge(words)?;
            let next_position = self.traversal.positions[next.index()] as usize;
            let row = self.row(next_position);
            let entry = &mut self.entries[row];
            let changed = if self.reached[next_position] {
                let mut changed = false;
                for (stored, incoming) in entry.iter_mut().zip(&self.state) {
                    let merged = Cell {
                        initialized: stored.initialized & incoming.initialized,
                        written: stored.written | incoming.written,
                    };
                    changed |= merged != *stored;
                    *stored = merged;
                }
                changed
            } else {
                entry.copy_from_slice(&self.state);
                self.reached[next_position] = true;
                true
            };
            if changed && (!first_sweep || next_position <= position) && !self.queued[next_position]
            {
                self.queued[next_position] = true;
                self.work.push_back(next);
            }
        }
        Ok(())
    }
}

struct Budget(usize);

impl Budget {
    fn charge(&mut self, steps: usize) -> Result<(), &'static str> {
        self.0 = self
            .0
            .checked_sub(steps)
            .ok_or("scalar initialization analysis exceeds 32000000 steps")?;
        Ok(())
    }
}

struct Transfer<'a> {
    model: &'a Model,
    graph: &'a Graph,
    body: &'a Body,
    paths: &'a Paths,
    borrow_profile: bool,
    drop_projections: &'a [bool],
    budget: Budget,
    view_move: Option<(u32, Issue)>,
    move_words: usize,
    moved: Option<Place>,
}

impl Transfer<'_> {
    fn run(
        &mut self,
        block: &Block,
        layout: &[LocalState],
        state: &mut [Cell],
        diagnose: bool,
    ) -> Check {
        let locals = self.model.locals(self.body);
        let mut statements = self.model.statements(block);
        if block.terminator.successors()[0].is_none() {
            // Final lifetime ends have no successor to observe their state.
            while let Some((last, rest)) = statements.split_last() {
                if !matches!(
                    last.kind,
                    Instruction::Dead(_) | Instruction::EndStorage { .. }
                ) {
                    break;
                }
                self.budget.charge(1)?;
                statements = rest;
            }
        }
        self.budget.charge(statements.len())?;
        for (index, statement) in statements.iter().enumerate() {
            let diagnostic = match statement.kind {
                Instruction::Live(local) => {
                    let initialized = matches!(locals[local.index()].role, LocalRole::Parameter(_));
                    if let Some(bit) = layout[local.index()].bit {
                        let bits = self.local_bits(local, bit);
                        self.update(state, bits, Some(initialized), initialized)?;
                    }
                    None
                }
                Instruction::Dead(local) => {
                    if let Some(bit) = layout[local.index()].bit {
                        let bits = self.local_bits(local, bit);
                        self.update(state, bits, Some(false), false)?;
                    }
                    None
                }
                Instruction::EndStorage { first, last } => {
                    self.reset_suffix(locals, layout, state, first, last)?;
                    None
                }
                Instruction::Store(Place::Local(local), _)
                    if diagnose
                        && matches!(locals[local.index()].role, LocalRole::GuardView(_)) =>
                {
                    Some("cannot assign through a guard binding")
                }
                Instruction::Store(Place::Local(local), _) => {
                    if let Some(index) = layout[local.index()].bit {
                        let (cell, mask) = bit(state, index);
                        let repeated =
                            diagnose && cell.written & mask != 0 && !locals[local.index()].mutable;
                        let bits = self.local_bits(local, index);
                        self.update(state, bits, Some(true), true)?;
                        repeated.then_some("cannot assign twice to an immutable local")
                    } else {
                        None
                    }
                }
                Instruction::Store(Place::Static(def), _)
                    if diagnose && !self.graph.mutable_static(def) =>
                {
                    Some("cannot assign to immutable static storage")
                }
                Instruction::Store(place @ Place::Projection(_), _) => {
                    self.write_projected(place, layout, state, diagnose)?
                }
                Instruction::Project(id) if diagnose => {
                    let projection = self.model.projection(self.body, id);
                    match projection.kind {
                        ProjectionKind::Index { .. }
                        | ProjectionKind::Slice(
                            SliceProjection::Range(..) | SliceProjection::Subslice(..),
                        ) => self
                            .check_index_base(projection.base, layout, state)?
                            .map(|_| "indexed array may be uninitialized or moved"),
                        ProjectionKind::Dereference { raw, .. } => {
                            self.check_read(projection.base, layout, state)?.map(|_| {
                                if raw {
                                    "indexed array may be uninitialized or moved"
                                } else {
                                    "dereferenced pointer may be uninitialized or moved"
                                }
                            })
                        }
                        ProjectionKind::OwnedDeref { .. } => {
                            let missing = if let Some(access) = self.access(projection.base) {
                                !self.initialized(state, Bits::one(access.bits.start))?
                            } else {
                                self.check_read(projection.base, layout, state)?.is_some()
                            };
                            missing.then_some("dereferenced box may be uninitialized or moved")
                        }
                        _ => None,
                    }
                }
                kind @ (Instruction::Validate(place) | Instruction::CaptureInput(place))
                    if diagnose =>
                {
                    self.check_read(place, layout, state)?.map(|_| match kind {
                        Instruction::CaptureInput(_) => {
                            "closure wildcard input may be uninitialized or moved"
                        }
                        _ => "pattern input may be uninitialized or moved",
                    })
                }
                Instruction::BindView(local, place) => {
                    let error = if diagnose {
                        self.check_read(place, layout, state)?
                            .map(|_| "guard binding may be uninitialized or moved")
                    } else {
                        None
                    };
                    if let Some(bit) = layout[local.index()].bit {
                        self.update(state, self.local_bits(local, bit), Some(true), true)?;
                    }
                    error
                }
                Instruction::GuardUse(view) if diagnose => {
                    let view = &self.model.guard_views[view as usize];
                    // A live view needs its entire origin initialized, even
                    // when the user only projects one field through it.
                    let place = view.origin.unwrap_or(Place::Local(view.local));
                    self.check_read(place, layout, state)?
                        .map(|_| "guard binding may be uninitialized or moved")
                }
                Instruction::GuardEnd(guard) if diagnose => {
                    let views = &self.model.guards[guard as usize].views;
                    for view in &self.model.guard_views[views.start as usize..views.end as usize] {
                        self.budget.charge(1)?;
                        let place = view.origin.unwrap_or(Place::Local(view.local));
                        if self.check_read(place, layout, state)?.is_some() {
                            return Ok(Some((
                                block.statements.start + index as u32,
                                Issue {
                                    site: self.body.source.child(locals[view.local.index()].source),
                                    message: "guard binding may be uninitialized at guard completion",
                                    moved: None,
                                },
                            )));
                        }
                    }
                    None
                }
                Instruction::Eval(value) => {
                    if diagnose && self.paths.has_views {
                        self.check_view_move(
                            value,
                            block.statements.start + index as u32,
                            statement,
                        );
                    }
                    if diagnose
                        && !self.drop_projections.is_empty()
                        && matches!(
                            self.model.value(self.body, value).kind,
                            Rvalue::Read(Place::Projection(id), ReadKind::Move)
                                if self.drop_projections[id.index()]
                                    && !matches!(self.paths.origin(Place::Projection(id)), Origin::Borrowed)
                        )
                    {
                        Some("cannot move a non-Copy field out of a type that implements Drop")
                    } else {
                        self.eval(value, layout, state, diagnose)?
                    }
                }
                _ => None,
            };
            if let Some(message) = diagnostic {
                return Ok(Some((
                    block.statements.start + index as u32,
                    Issue {
                        site: self.body.source.child(statement.source),
                        message,
                        moved: self.moved.take(),
                    },
                )));
            }
        }
        Ok(None)
    }

    fn check_view_move(&mut self, value: ValueId, position: u32, statement: &super::Statement) {
        if self
            .view_move
            .as_ref()
            .is_some_and(|(earlier, _)| *earlier <= position)
        {
            return;
        }
        let data = self.model.value(self.body, value);
        let from_view = |place| self.paths.through_view(self.model, self.body, place);
        if matches!(data.kind, Rvalue::Read(place, ReadKind::Move) if from_view(place)) {
            // Preserve the more specific initialization and live-guard
            // diagnostics where either already rejects this path.
            self.view_move = Some((
                position,
                Issue {
                    site: self.body.source.child(statement.source),
                    message: "cannot move a non-Copy value out of a guard binding",
                    moved: None,
                },
            ));
        }
    }

    fn eval(
        &mut self,
        id: ValueId,
        layout: &[LocalState],
        state: &mut [Cell],
        diagnose: bool,
    ) -> Result<Option<&'static str>, &'static str> {
        if !diagnose && !self.body.has(Body::MOVES) {
            return Ok(None);
        }
        let value = self.model.value(self.body, id);
        let diagnostic = match value.kind {
            Rvalue::Read(place, kind) => {
                self.read(place, layout, state, diagnose, kind == ReadKind::Move)?
            }
            Rvalue::VariantTest(place, ..) if diagnose => self
                .check_read(place, layout, state)?
                .map(|_| "pattern input may be uninitialized or moved"),
            Rvalue::Borrow(place, _) if diagnose => self
                .check_read(place, layout, state)?
                .map(|_| "borrowed place may be uninitialized or moved"),
            Rvalue::RangeTest(place, ..)
            | Rvalue::SliceTest(place, ..)
            | Rvalue::Length(place)
            | Rvalue::TextTest(place, ..)
                if diagnose =>
            {
                self.check_read(place, layout, state)?
            }
            _ => None,
        };
        if let Some(bits) = self.paths.temporary_span(id) {
            self.update(state, bits, Some(true), true)?;
        }
        Ok(diagnostic)
    }

    fn access(&self, place: Place) -> Option<Access> {
        if !self.body.has(Body::MOVES) {
            return None;
        }
        let place = self.paths.resolve_view(place);
        if let Place::Projection(id) = place {
            return self.paths.projection(id).copied();
        }
        self.paths.span(self.paths.root(place)?).map(Access::whole)
    }

    fn read(
        &mut self,
        place: Place,
        layout: &[LocalState],
        state: &mut [Cell],
        diagnose: bool,
        moving: bool,
    ) -> Result<Option<&'static str>, &'static str> {
        if !diagnose && !moving {
            return Ok(None);
        }
        let Some(access) = self.access(place) else {
            if !diagnose {
                return Ok(None);
            }
            if moving {
                match self.paths.origin(place) {
                    Origin::Static(_) => {
                        return Ok(Some("cannot move a non-Copy value out of static storage"));
                    }
                    Origin::Borrowed => {
                        let message = if self.borrow_profile {
                            "cannot move a non-Copy value out of a reference"
                        } else {
                            "cannot move a non-Copy value out of borrowed storage"
                        };
                        return Ok(Some(message));
                    }
                    _ => {}
                }
            }
            return Ok(self.check_untracked_read(place, layout, state));
        };
        if diagnose && !self.initialized(state, access.bits)? {
            self.record_failed_read(place, access.bits, state);
            return Ok(Some(uninitialized(moving)));
        }
        if moving {
            if access.indexed {
                return Ok(
                    diagnose.then_some("cannot move a non-Copy value through array indexing")
                );
            }
            if !access.empty {
                self.update(state, access.bits, None, false)?;
            }
        }
        Ok(None)
    }

    fn local_bits(&self, local: LocalId, index: NonZeroU32) -> Bits {
        if self.body.has(Body::MOVES)
            && let Some(bits) = self.paths.span(Root::Local(local))
        {
            return bits;
        }
        Bits::one(index.get() - 1)
    }

    fn local_root(&self, place: Place) -> Option<LocalId> {
        if self.body.has(Body::MOVES) {
            return match self.paths.root(place) {
                Some(Root::Local(local)) => Some(local),
                _ => None,
            };
        }
        match self.model.place_root(self.body, place) {
            Some(Place::Local(local)) => Some(local),
            _ => None,
        }
    }

    fn write_projected(
        &mut self,
        place: Place,
        layout: &[LocalState],
        state: &mut [Cell],
        diagnose: bool,
    ) -> Result<Option<&'static str>, &'static str> {
        const MISSING_PARENT: &str =
            "cannot assign a field of an uninitialized or wholly moved value";
        let Some(local) = self.local_root(place) else {
            let immutable_static = diagnose
                && self.body.has(Body::MOVES)
                && matches!(self.paths.origin(place), Origin::Static(def) if !self.graph.mutable_static(def));
            return Ok(immutable_static.then_some("cannot assign to immutable static storage"));
        };
        if diagnose && !self.model.locals(self.body)[local.index()].mutable {
            return Ok(Some("cannot assign through an immutable local"));
        }
        let Place::Projection(id) = place else {
            unreachable!()
        };
        if let Some(access) = self.paths.projection(id) {
            if access.union != UnionAccess::None {
                if diagnose {
                    if self.initialized(state, access.bits)? {
                        return Ok(None);
                    }
                    let (cell, mask) = bit(state, NonZeroU32::new(access.bits.start + 1).unwrap());
                    let after_move = access.union == UnionAccess::Field
                        && self.paths.union_move_mask(access.bits.start as usize / 64)
                            & cell.written
                            & mask
                            != 0;
                    let parent_ready = match access.parent() {
                        Some(parent) if after_move => self.initialized(state, Bits::one(parent))?,
                        _ => true,
                    };
                    if !after_move || !parent_ready {
                        return Ok(Some(
                            "cannot assign a union field of an uninitialized or wholly moved value",
                        ));
                    }
                }
                if access.union == UnionAccess::Field {
                    self.update(state, access.bits, Some(true), true)?;
                }
                return Ok(None);
            }
            if let Some(parent) = access.parent()
                && diagnose
                && !self.initialized(state, Bits::one(parent))?
            {
                return Ok(Some(MISSING_PARENT));
            }
            if !access.indexed && !access.empty {
                self.update(state, access.bits, Some(true), true)?;
            }
            return Ok(None);
        }
        Ok(if diagnose {
            self.check_untracked_read(place, layout, state)
                .map(|_| MISSING_PARENT)
        } else {
            None
        })
    }

    fn check_index_base(
        &mut self,
        mut place: Place,
        layout: &[LocalState],
        state: &[Cell],
    ) -> Result<Option<&'static str>, &'static str> {
        if let Some(access) = self.access(place) {
            return self.check_path_read(place, access.bits, state);
        }
        while let Place::Projection(id) = place {
            let projection = self.model.projection(self.body, id);
            match projection.kind {
                ProjectionKind::Field { .. }
                | ProjectionKind::Elements { .. }
                | ProjectionKind::Subarray { .. } => place = projection.base,
                // An earlier index already checked this root.
                ProjectionKind::Index { .. }
                | ProjectionKind::Dereference { .. }
                | ProjectionKind::OwnedDeref { .. }
                | ProjectionKind::Slice(_) => return Ok(None),
            }
        }
        self.check_read(place, layout, state)
    }

    fn check_read(
        &mut self,
        place: Place,
        layout: &[LocalState],
        state: &[Cell],
    ) -> Result<Option<&'static str>, &'static str> {
        if let Some(access) = self.access(place) {
            return self.check_path_read(place, access.bits, state);
        }
        Ok(self.check_untracked_read(place, layout, state))
    }

    fn check_path_read(
        &mut self,
        place: Place,
        bits: Bits,
        state: &[Cell],
    ) -> Result<Option<&'static str>, &'static str> {
        if self.initialized(state, bits)? {
            return Ok(None);
        }
        self.record_failed_read(place, bits, state);
        Ok(Some(uninitialized(false)))
    }

    fn record_failed_read(&mut self, place: Place, bits: Bits, state: &[Cell]) {
        if self.move_words != 0
            && masks(bits).any(|(word, mask)| state[self.move_words + word].written & mask != 0)
        {
            self.moved = Some(self.paths.resolve_view(place));
        }
    }

    fn check_untracked_read(
        &self,
        place: Place,
        layout: &[LocalState],
        state: &[Cell],
    ) -> Option<&'static str> {
        let local = self.local_root(place)?;
        let index = (layout[local.index()].bit?.get() - 1) as usize;
        (state[index / 64].initialized & (1 << (index % 64)) == 0).then_some(uninitialized(false))
    }

    fn reset_suffix(
        &mut self,
        locals: &[Local],
        layout: &[LocalState],
        state: &mut [Cell],
        first: LocalId,
        last: LocalId,
    ) -> Result<(), &'static str> {
        let mut nearest = layout[last.index()].nearest;
        // Storage predecessors always have lower IDs. Stop after the first
        // local in this action's suffix, including when it needs no state bit.
        while let Some(local) = nearest.filter(|local| local.index() >= first.index()) {
            self.budget.charge(1)?;
            let bits = self.local_bits(local, layout[local.index()].bit.unwrap());
            self.update(state, bits, Some(false), false)?;
            nearest = locals[local.index()]
                .storage_parent
                .and_then(|p| layout[p.index()].nearest);
        }
        Ok(())
    }

    fn initialized(&mut self, state: &[Cell], bits: Bits) -> Result<bool, &'static str> {
        for (word, mask) in masks(bits) {
            self.budget.charge(1)?;
            if state[word].initialized & mask != mask {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn update(
        &mut self,
        state: &mut [Cell],
        bits: Bits,
        written: Option<bool>,
        initialized: bool,
    ) -> Result<(), &'static str> {
        // The scalar transfer already paid for its statement. Charge the
        // extra words touched by a selected subtree separately.
        if (bits.start / 64) != (bits.end.saturating_sub(1) / 64) {
            self.budget
                .charge(((bits.end - 1) / 64 - bits.start / 64) as usize)?;
        }
        for (word, mask) in masks(bits) {
            let cell = &mut state[word];
            if initialized {
                cell.initialized |= mask;
            } else {
                cell.initialized &= !mask;
            }
            // Mutable union paths use the spare written bit to remember a
            // move. A field can restore a moved union, while a first write
            // still requires the whole union to be initialized.
            match written {
                Some(true) => cell.written |= mask & !self.paths.union_move_mask(word),
                Some(false) => cell.written &= !mask,
                None => cell.written |= mask & self.paths.union_move_mask(word),
            }
            if self.move_words != 0 {
                // The second half of the row uses the same union at CFG
                // joins as the written bits. Reinitialization kills a move.
                let moved = &mut state[self.move_words + word].written;
                if written.is_none() {
                    *moved |= mask;
                } else {
                    *moved &= !mask;
                }
            }
        }
        Ok(())
    }
}

fn uninitialized(moving: bool) -> &'static str {
    if moving {
        "local may be uninitialized or moved at this read"
    } else {
        "local may be uninitialized at this read"
    }
}

fn bit(state: &mut [Cell], bit: NonZeroU32) -> (&mut Cell, u64) {
    let index = (bit.get() - 1) as usize;
    (&mut state[index / 64], 1 << (index % 64))
}

fn masks(bits: Bits) -> impl Iterator<Item = (usize, u64)> {
    debug_assert!(bits.start < bits.end);
    let first = bits.start / 64;
    let last = (bits.end - 1) / 64;
    (first..=last).map(move |word| {
        let start = if word == first {
            u64::MAX << (bits.start % 64)
        } else {
            u64::MAX
        };
        let end = if word == last {
            u64::MAX >> (63 - (bits.end - 1) % 64)
        } else {
            u64::MAX
        };
        (word as usize, start & end)
    })
}
