use super::drop_origins::{Demand, DropFacts, Origins};
use super::points::Points;
use super::provenance::Location;
use super::regions::Regions;
use super::{
    BlockId, Body, Budget, Check, Context, DropRegions, Instruction, LoanFacts, Local, Place,
    Places, ProjectionKind, ReadKind, RegionWalk, Rvalue, Shape, SliceProjection, Terminator,
    TypeId, TypedCrate, Value, ValueId,
};
use crate::fasthash::{HashMap, HashSet};
use crate::names::types::ir::table_index;

#[derive(Clone, Copy)]
struct DropUse {
    entity: u32,
    ty: TypeId,
    point: u32,
    block: BlockId,
}

pub(super) struct Liveness {
    uses: Vec<(u32, u32, BlockId)>,
    definitions: Vec<u32>,
    temporary_definitions: Vec<u32>,
    block_definitions: Vec<(u32, u32)>,
    live_ends: Vec<u32>,
    intervals: Vec<(u32, u32, u32)>,
    visited: Vec<u32>,
    pending: Vec<(u32, BlockId)>,
    required: Vec<u32>,
    walk: RegionWalk,
    drop_uses: Vec<DropUse>,
    move_kills: HashMap<u32, u32>,
    drop_regions: DropRegions,
    origins: Origins,
}

impl Default for Liveness {
    fn default() -> Self {
        Self {
            uses: Vec::new(),
            definitions: Vec::new(),
            temporary_definitions: Vec::new(),
            block_definitions: Vec::new(),
            live_ends: Vec::new(),
            intervals: Vec::new(),
            visited: Vec::new(),
            pending: Vec::new(),
            required: Vec::new(),
            walk: RegionWalk::loan_use(),
            drop_uses: Vec::new(),
            move_kills: HashMap::default(),
            drop_regions: DropRegions::default(),
            origins: Origins::default(),
        }
    }
}

impl Liveness {
    #[expect(
        clippy::too_many_arguments,
        reason = "region seeding reads the type and drop proofs while updating place and opaque write liveness separately"
    )]
    pub(super) fn seed(
        &mut self,
        cx: &Context<'_>,
        typed: &TypedCrate,
        proof: &LoanFacts<'_>,
        points: &Points,
        regions: &mut Regions,
        places: &Places,
        drop_facts: &mut DropFacts,
        opaque_writes: &HashSet<TypeId>,
        budget: &mut Budget,
    ) -> Check<()> {
        drop_facts.clear();
        self.mark_opaque(typed, proof, regions, opaque_writes, budget)?;
        let versioned = regions.versioned();
        let pointwise = regions.has_pointwise_uses();
        if versioned {
            self.origins.clear();
        }
        if pointwise {
            self.definitions.clear();
            self.definitions.resize(points.len() as usize, u32::MAX);
        }
        self.uses.clear();
        self.drop_uses.clear();
        self.move_kills.clear();
        self.drop_regions.reset();
        let locals = cx.model.locals(cx.body);
        let local_count = table_index(locals.len())?;
        for &block in &points.order {
            let entry = &cx.blocks()[block.index()];
            let start = points.block(block).start;
            for (offset, statement) in cx.model.statements(entry).iter().enumerate() {
                budget.charge(1)?;
                let point = start + table_index(offset)?;
                if let Instruction::GuardEnd(id) = statement.kind {
                    let guard = &cx.model.guards[id as usize];
                    budget.charge(guard.tests.len() + guard.bindings.len())?;
                }
                let mut record = Recorder {
                    cx,
                    uses: &mut self.uses,
                    block,
                    point,
                    local_count,
                };
                if let Some(entity) = record.statement(&statement.kind) {
                    if versioned && cx.types.has_regions(entity_type(cx, locals, entity)) {
                        self.origins.define(entity, block, point);
                    }
                    if pointwise {
                        self.definitions[point as usize] = entity;
                    }
                }
                let destruction = match statement.kind {
                    Instruction::Destroy(index) => {
                        let op = cx.model.destruction.operations[index as usize];
                        Some((op.place, op.ty))
                    }
                    Instruction::DestroyParts(index) => {
                        let op = cx.model.destruction.partials[index as usize];
                        Some((op.access, op.ty))
                    }
                    Instruction::RequireDestruction(local) => Some((
                        Place::Local(local),
                        cx.model.locals(cx.body)[local.index()].ty,
                    )),
                    _ => None,
                };
                if let Some((place, ty)) = destruction
                    && cx.types.has_regions(ty)
                    && let Some(entity) = record.entity(place)
                {
                    self.drop_uses.push(DropUse {
                        entity,
                        ty,
                        point,
                        block,
                    });
                }
                if let Instruction::Eval(id) = statement.kind {
                    let value = cx.value(id);
                    if cx.body.has(Body::DESTRUCTION)
                        && (cx.types.needs_drop(value.ty)
                            || versioned && cx.types.has_regions(value.ty))
                        && let Rvalue::Read(
                            place @ (Place::Local(_) | Place::Temporary(_)),
                            ReadKind::Move,
                        ) = value.kind
                        && let Some(entity) = record.entity(place)
                    {
                        if versioned {
                            self.origins.define(entity, block, point);
                        }
                        if pointwise && cx.types.needs_drop(value.ty) {
                            self.move_kills.insert(point, entity);
                        }
                    }
                    if pointwise {
                        self.seed_eval(cx, typed, proof, regions, point, value, budget)?;
                    }
                }
            }
            if let Terminator::Return(id) | Terminator::Branch(id, ..) | Terminator::Yield(id, _) =
                entry.terminator
            {
                Recorder {
                    cx,
                    uses: &mut self.uses,
                    block,
                    point: points.block(block).end - 1,
                    local_count,
                }
                .value(id);
            }
        }
        if pointwise {
            self.propagate(cx, typed, proof, points, regions, budget)?;
            self.propagate_drops(cx, typed, proof, points, regions, budget)?;
        }
        if versioned {
            self.origin_demands(cx, typed, proof, regions, budget)?;
            self.origins.solve(
                cx, typed, proof, points, places, regions, drop_facts, budget,
            )?;
        }
        Ok(())
    }

    fn mark_opaque(
        &mut self,
        typed: &TypedCrate,
        proof: &LoanFacts<'_>,
        regions: &mut Regions,
        opaque_writes: &HashSet<TypeId>,
        budget: &mut Budget,
    ) -> Check<()> {
        self.required.clear();
        for &ty in opaque_writes {
            let free = self.walk.free(typed, ty);
            budget.charge(1 + free.len())?;
            self.required
                .extend(free.iter().filter_map(|&region| proof.resolve(region)));
        }
        regions.mark_opaque(&self.required, budget)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "an evaluation seed needs both its point and its value in addition to the shared type and region evidence"
    )]
    fn seed_eval(
        &mut self,
        cx: &Context<'_>,
        typed: &TypedCrate,
        proof: &LoanFacts<'_>,
        regions: &mut Regions,
        point: u32,
        value: &Value,
        budget: &mut Budget,
    ) -> Check<()> {
        let ty = match value.kind {
            Rvalue::Borrow(..) => value.ty,
            Rvalue::Repeat(_) => match cx.types.get(value.ty) {
                Shape::Array(element, [0, 0]) => element,
                _ => return Ok(()),
            },
            Rvalue::Constrain(_) => match cx.types.get(value.ty) {
                Shape::Tuple(_) | Shape::Aggregate(..) | Shape::DependentArray(..) => value.ty,
                Shape::Array(_, length) if length != [0, 0] => value.ty,
                _ => return Ok(()),
            },
            _ => return Ok(()),
        };
        let free = self.walk.free(typed, ty);
        collect_regions(&mut self.required, regions, proof, free, false, budget)?;
        seed(regions, &self.required, point, budget)
    }

    fn origin_demands(
        &mut self,
        cx: &Context<'_>,
        typed: &TypedCrate,
        proof: &LoanFacts<'_>,
        regions: &Regions,
        budget: &mut Budget,
    ) -> Check<()> {
        let locals = cx.model.locals(cx.body);
        for &(entity, point, block) in &self.uses {
            let ty = entity_type(cx, locals, entity);
            let free = self.walk.free(typed, ty);
            collect_regions(&mut self.required, regions, proof, free, true, budget)?;
            for &region in &self.required {
                self.origins.require(
                    region,
                    false,
                    Demand {
                        entity,
                        at: Location { block, point },
                    },
                );
            }
        }
        self.walk
            .check_budget("runtime region type walk budget exhausted")?;
        for &DropUse {
            entity,
            ty,
            point,
            block,
        } in &self.drop_uses
        {
            let free = self.drop_regions.required(typed, ty, budget)?;
            collect_regions(&mut self.required, regions, proof, free, true, budget)?;
            for &region in &self.required {
                self.origins.require(
                    region,
                    cx.body.has(Body::IMAGINARY),
                    Demand {
                        entity,
                        at: Location { block, point },
                    },
                );
            }
        }
        Ok(())
    }

    fn propagate(
        &mut self,
        cx: &Context<'_>,
        typed: &TypedCrate,
        proof: &LoanFacts<'_>,
        points: &Points,
        regions: &mut Regions,
        budget: &mut Budget,
    ) -> Check<()> {
        self.uses
            .sort_unstable_by_key(|&(entity, point, _)| (entity, point));
        self.visited.clear();
        self.visited.resize(points.len() as usize, u32::MAX);
        let locals = cx.model.locals(cx.body);
        self.temporary_definitions.clear();
        self.intervals.clear();
        let batch = self.uses.len() >= 64;
        if batch {
            // Large aggregates can hold many temporaries of the same reference
            // type live until one use. Index their definitions for interval seeding.
            self.temporary_definitions
                .resize(cx.body.values.indices().len(), u32::MAX);
            self.block_definitions.clear();
            self.live_ends.resize(points.len() as usize, 0);
            let local_count = table_index(locals.len())?;
            for (point, &entity) in self.definitions.iter().enumerate() {
                let point = table_index(point)?;
                if let Some(slot) = entity
                    .checked_sub(local_count)
                    .and_then(|id| self.temporary_definitions.get_mut(id as usize))
                {
                    *slot = point;
                }
                if entity != u32::MAX && cx.types.has_regions(entity_type(cx, locals, entity)) {
                    self.block_definitions.push((entity, point));
                }
            }
            self.block_definitions.sort_unstable();
        }
        for group in self.uses.chunk_by(|a, b| a.0 == b.0) {
            let entity = group[0].0;
            let ty = entity_type(cx, locals, entity);
            let free = self.walk.free(typed, ty);
            collect_regions(&mut self.required, regions, proof, free, false, budget)?;
            if self.required.is_empty() {
                continue;
            }
            let (_, first, block) = group[0];
            let &(_, last, last_block) = group.last().ok_or("missing liveness group")?;
            if let &[region] = self.required.as_slice()
                && let Some(&definition) = (entity as usize)
                    .checked_sub(locals.len())
                    .and_then(|id| self.temporary_definitions.get(id))
                && block == last_block
                && points.block(block).start <= definition
                && definition < first
            {
                budget.charge(1)?;
                self.intervals.push((region, definition + 1, last));
                continue;
            }
            if batch {
                BlockLiveness {
                    points,
                    definitions: &self.block_definitions,
                    visited: &mut self.visited,
                    live_ends: &mut self.live_ends,
                    pending: &mut self.pending,
                    required: &self.required,
                }
                .propagate(group, regions, budget)?;
                continue;
            }
            self.pending.clear();
            for &(_, point, block) in group {
                if self.visited[point as usize] != entity {
                    self.visited[point as usize] = entity;
                    seed(regions, &self.required, point, budget)?;
                    self.pending.push((point, block));
                }
            }
            while let Some((point, block)) = self.pending.pop() {
                for (previous, block) in points.before(point, block) {
                    budget.charge(1)?;
                    if self.visited[previous as usize] == entity
                        || self.definitions[previous as usize] == entity
                    {
                        continue;
                    }
                    self.visited[previous as usize] = entity;
                    seed(regions, &self.required, previous, budget)?;
                    self.pending.push((previous, block));
                }
            }
        }
        self.walk
            .check_budget("runtime region type walk budget exhausted")?;
        self.seed_intervals(regions, budget)
    }

    fn seed_intervals(&mut self, regions: &mut Regions, budget: &mut Budget) -> Check<()> {
        self.intervals.sort_unstable();
        let mut intervals = self.intervals.iter().copied();
        let Some((mut region, mut first, mut last)) = intervals.next() else {
            return Ok(());
        };
        for (next, start, end) in intervals {
            if next == region && start <= last + 1 {
                last = last.max(end);
            } else {
                regions.seed_interval(region, first, last, budget)?;
                (region, first, last) = (next, start, end);
            }
        }
        regions.seed_interval(region, first, last, budget)
    }

    fn propagate_drops(
        &mut self,
        cx: &Context<'_>,
        typed: &TypedCrate,
        proof: &LoanFacts<'_>,
        points: &Points,
        regions: &mut Regions,
        budget: &mut Budget,
    ) -> Check<()> {
        if self.drop_uses.is_empty() {
            return Ok(());
        }
        self.drop_uses
            .sort_unstable_by_key(|usage| (usage.entity, usage.ty.index(), usage.point));
        self.visited.fill(u32::MAX);
        budget.charge(self.move_kills.len())?;
        let moved: HashSet<_> = self.move_kills.values().copied().collect();
        let mut reaching = Vec::new();
        for (epoch, group) in self
            .drop_uses
            .chunk_by(|a, b| (a.entity, a.ty) == (b.entity, b.ty))
            .enumerate()
        {
            let entity = group[0].entity;
            let free = self.drop_regions.required(typed, group[0].ty, budget)?;
            collect_regions(&mut self.required, regions, proof, free, false, budget)?;
            if self.required.is_empty() {
                continue;
            }
            let epoch = table_index(epoch)?;
            let may_move = moved.contains(&entity);
            for &DropUse { point, block, .. } in group {
                if self.visited[point as usize] != epoch {
                    self.visited[point as usize] = epoch;
                    self.pending.push((point, block));
                }
            }
            while let Some((point, block)) = self.pending.pop() {
                if !may_move {
                    seed(regions, &self.required, point, budget)?;
                } else if point == 0 {
                    reaching.push((point, block));
                }
                for (previous, pred) in points.before(point, block) {
                    budget.charge(1)?;
                    if self.move_kills.get(&previous) == Some(&entity)
                        || (pred != block
                            && matches!(cx.blocks()[pred.index()].terminator,
                            Terminator::FalseEdge(real, _) if real != block))
                    {
                        continue;
                    }
                    if self.definitions[previous as usize] == entity {
                        if may_move {
                            reaching.push((point, block));
                        }
                    } else if self.visited[previous as usize] != epoch {
                        self.visited[previous as usize] = epoch;
                        self.pending.push((previous, pred));
                    }
                }
            }
            // A conditional drop at a join also reaches backwards along
            // the branch that moved its owner. Seed only the part of that
            // search reachable from a definition without crossing a move.
            while let Some((point, block)) = reaching.pop() {
                budget.charge(1)?;
                if self.visited[point as usize] != epoch {
                    continue;
                }
                self.visited[point as usize] = u32::MAX;
                seed(regions, &self.required, point, budget)?;
                if self.definitions[point as usize] == entity
                    || self.move_kills.get(&point) == Some(&entity)
                {
                    continue;
                }
                if point + 1 < points.block(block).end {
                    reaching.push((point + 1, block));
                } else {
                    let term = cx.blocks()[block.index()].terminator;
                    for next in term.successors().into_iter().flatten() {
                        if !matches!(term, Terminator::FalseEdge(real, _) if real != next) {
                            reaching.push((points.block(next).start, next));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

struct BlockLiveness<'a> {
    points: &'a Points,
    definitions: &'a [(u32, u32)],
    visited: &'a mut [u32],
    live_ends: &'a mut [u32],
    pending: &'a mut Vec<(u32, BlockId)>,
    required: &'a [u32],
}

impl BlockLiveness<'_> {
    fn propagate(
        self,
        group: &[(u32, u32, BlockId)],
        regions: &mut Regions,
        budget: &mut Budget,
    ) -> Check<()> {
        let entity = group[0].0;
        let start = self.definitions.partition_point(|&(def, _)| def < entity);
        let end = self.definitions.partition_point(|&(def, _)| def <= entity);
        let definitions = &self.definitions[start..end];
        self.pending
            .extend(group.iter().rev().map(|&(_, point, block)| (point, block)));
        while let Some((point, block)) = self.pending.pop() {
            budget.charge(1)?;
            let entry = self.points.block(block).start;
            // Uses at a definition read the old value. The definition only
            // kills liveness arriving from later points in the same block.
            let end = definitions.partition_point(|&(_, definition)| definition < point);
            let first = if end == 0 {
                entry
            } else {
                entry.max(definitions[end - 1].1 + 1)
            };
            let slot = first as usize;
            let seen = self.visited[slot] == entity;
            let fresh = if seen {
                self.live_ends[slot] + 1
            } else {
                first
            };
            if fresh > point {
                continue;
            }
            self.visited[slot] = entity;
            self.live_ends[slot] = point;
            for &region in self.required {
                regions.seed_interval(region, fresh, point, budget)?;
            }
            if !seen && first == entry {
                self.pending.extend(self.points.before(entry, block));
            }
        }
        Ok(())
    }
}

fn entity_type(cx: &Context<'_>, locals: &[Local], entity: u32) -> TypeId {
    if let Some(local) = locals.get(entity as usize) {
        local.ty
    } else {
        cx.value(ValueId::new(entity as usize - locals.len())).ty
    }
}

fn collect_regions(
    required: &mut Vec<u32>,
    regions: &Regions,
    proof: &LoanFacts<'_>,
    free: &[crate::names::types::store::Region],
    origins: bool,
    budget: &mut Budget,
) -> Check<()> {
    budget.charge(free.len())?;
    required.clear();
    required.extend(
        free.iter()
            .filter_map(|&region| proof.resolve(region))
            .filter(|&region| {
                !regions.always_live(region) && regions.uses_origins(region) == origins
            }),
    );
    Ok(())
}

fn seed(regions: &mut Regions, required: &[u32], point: u32, budget: &mut Budget) -> Check<()> {
    budget.charge(required.len())?;
    for &region in required {
        regions.seed(region, point)?;
    }
    Ok(())
}

struct Recorder<'a, 'b> {
    cx: &'a Context<'a>,
    uses: &'b mut Vec<(u32, u32, BlockId)>,
    block: BlockId,
    point: u32,
    local_count: u32,
}

impl Recorder<'_, '_> {
    fn entity(&self, mut place: Place) -> Option<u32> {
        while let Place::Projection(id) = place {
            place = self.cx.model.projection(self.cx.body, id).base;
        }
        match place {
            Place::Local(id) => Some(id.ordinal()),
            Place::Temporary(id) => Some(self.local_count + id.ordinal()),
            Place::Static(_) | Place::Projection(_) => None,
        }
    }
    fn record(&mut self, entity: u32, ty: TypeId) {
        if self.cx.types.has_regions(ty) {
            self.uses.push((entity, self.point, self.block));
        }
    }

    fn value(&mut self, id: ValueId) {
        self.record(self.local_count + id.ordinal(), self.cx.value(id).ty);
    }

    fn place(&mut self, mut place: Place) {
        while let Place::Projection(id) = place {
            place = self.cx.model.projection(self.cx.body, id).base;
        }
        match place {
            Place::Local(id) => {
                let ty = self.cx.model.locals(self.cx.body)[id.index()].ty;
                self.record(id.ordinal(), ty);
            }
            Place::Temporary(id) => self.value(id),
            Place::Static(_) | Place::Projection(_) => {}
        }
    }

    fn statement(&mut self, statement: &Instruction) -> Option<u32> {
        match *statement {
            Instruction::Live(id) | Instruction::Dead(id) | Instruction::TransferTemporary(id) => {
                Some(id.ordinal())
            }
            Instruction::Eval(id) => {
                self.eval(id);
                Some(self.local_count + id.ordinal())
            }
            Instruction::Store(place, id) => {
                self.value(id);
                if let Place::Local(local) = place {
                    return Some(local.ordinal());
                }
                self.place(place);
                None
            }
            Instruction::Project(id) | Instruction::Select(id) => {
                let projection = self.cx.model.projection(self.cx.body, id);
                match projection.kind {
                    ProjectionKind::Index { index, .. } => self.value(index),
                    ProjectionKind::Slice(SliceProjection::Range(start, end)) => {
                        self.value(start);
                        self.value(end);
                    }
                    _ => {}
                }
                self.place(Place::Projection(id));
                None
            }
            Instruction::BindView(local, place) => {
                self.place(place);
                Some(local.ordinal())
            }
            Instruction::GuardEnd(id) => {
                let guard = &self.cx.model.guards[id as usize];
                for &place in self.cx.model.guard_tests
                    [guard.tests.start as usize..guard.tests.end as usize]
                    .iter()
                    .chain(
                        &self.cx.model.guard_bindings
                            [guard.bindings.start as usize..guard.bindings.end as usize],
                    )
                {
                    self.place(place);
                }
                None
            }
            Instruction::Validate(place)
            | Instruction::CaptureInput(place)
            | Instruction::Mention(place) => {
                self.place(place);
                None
            }
            _ => None,
        }
    }

    fn eval(&mut self, id: ValueId) {
        let cx = self.cx;
        match cx.value(id).kind {
            Rvalue::Read(place, _)
            | Rvalue::Borrow(place, _)
            | Rvalue::VariantTest(place, _)
            | Rvalue::RangeTest(place, _)
            | Rvalue::SliceTest(place, ..)
            | Rvalue::Length(place)
            | Rvalue::TextTest(place, _) => self.place(place),
            Rvalue::Repeat(id)
            | Rvalue::Reify(id)
            | Rvalue::Constrain(id)
            | Rvalue::Unary(_, id, _)
            | Rvalue::Cast(_, id) => self.value(id),
            Rvalue::Binary(_, left, right) => {
                self.value(left);
                self.value(right);
            }
            Rvalue::Aggregate(index) => {
                let fields = &cx.model.aggregates[index as usize].fields;
                for &(_, id) in &cx.model.fields[fields.start as usize..fields.end as usize] {
                    self.value(id);
                }
            }
            Rvalue::Call { callee, args, .. } => {
                self.value(callee);
                for &arg in cx.arguments(args) {
                    self.value(arg);
                }
            }
            _ => {}
        }
    }
}
