use crate::fasthash::{HashMap, HashSet};
use crate::names::types::ir::table_index;
use std::ops::Range;

use super::places::Places;
use super::points::Points;
use super::provenance::Location;
use super::regions::Regions;
use super::{
    BlockId, Budget, Check, Context, Instruction, LoanFacts, Place, RegionWalk, Rvalue, Shape,
    Terminator, TypeId, TypedCrate, ValueId,
};

const MAX_WORDS: usize = 500_000;

#[derive(Default)]
pub(super) struct DropFacts {
    words: HashMap<(u32, u32), u64>,
}

impl DropFacts {
    pub(super) fn clear(&mut self) {
        self.words.clear();
    }

    pub(super) fn word(&self, loan: u32, word: u32) -> u64 {
        if self.words.is_empty() {
            return 0;
        }
        self.words.get(&(loan, word)).copied().unwrap_or(0)
    }

    fn record(&mut self, loan: u32, range: Range<u32>, budget: &mut Budget) -> Check<()> {
        let mut first = range.start;
        while first < range.end {
            budget.charge(1)?;
            let word = first / 64;
            let last = (range.end - 1).min(first | 63);
            let bits = (u64::MAX << (first % 64)) & (u64::MAX >> (63 - last % 64));
            *self.words.entry((loan, word)).or_default() |= bits;
            if self.words.len() > MAX_WORDS {
                return Err("destructor loan state exceeds 500000 words");
            }
            first = last + 1;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) struct Demand {
    pub(super) entity: u32,
    pub(super) at: Location,
}

#[derive(Clone, Copy)]
struct Version {
    entity: u32,
    block: BlockId,
    first: u32,
    end: u32,
}

#[derive(Default)]
pub(super) struct Origins {
    definitions: Vec<(u32, BlockId, u32)>,
    demands: Vec<((u32, bool), Demand)>,
    versions: Vec<Version>,
    ids: HashMap<(u32, u32), u32>,
    edges: Vec<(u32, u32)>,
    pending: Vec<(u32, u32)>,
    visited: HashSet<(u32, u32)>,
    related: Vec<u32>,
    region_work: Vec<u32>,
    walk: RegionWalk,
}

impl Origins {
    pub(super) fn clear(&mut self) {
        self.definitions.clear();
        self.demands.clear();
    }

    pub(super) fn define(&mut self, entity: u32, block: BlockId, point: u32) {
        self.definitions.push((entity, block, point));
    }

    pub(super) fn require(&mut self, region: u32, real_only: bool, demand: Demand) {
        self.demands.push(((region, real_only), demand));
    }

    // A mutable borrow of storage carrying regions can modify reaching values
    // through an opaque call. Projected definitions retain their conservative
    // region treatment until the address itself is a versioned owner.
    pub(super) fn opaque_write(cx: &Context<'_>, instruction: Instruction) -> Option<TypeId> {
        let ty = match instruction {
            Instruction::Store(Place::Projection(id), _) => cx.model.projection(cx.body, id).ty,
            Instruction::Eval(id) if matches!(cx.value(id).kind, Rvalue::Borrow(_, borrow) if borrow.mutable()) =>
            {
                let Shape::Reference(_, _, child) = cx.types.get(cx.value(id).ty) else {
                    return None;
                };
                child
            }
            _ => return None,
        };
        cx.types.has_regions(ty).then_some(ty)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "drop origin solving joins separate point, place and region tables while mutating drop facts under one budget"
    )]
    pub(super) fn solve(
        &mut self,
        cx: &Context<'_>,
        typed: &TypedCrate,
        proof: &LoanFacts<'_>,
        points: &Points,
        places: &Places,
        regions: &Regions,
        facts: &mut DropFacts,
        budget: &mut Budget,
    ) -> Check<()> {
        budget.charge(self.definitions.len() + self.demands.len())?;
        self.definitions.sort_unstable_by_key(key);
        self.demands.sort_unstable_by_key(|&(key, _)| key);
        self.related.clear();
        self.related.resize(proof.runtime_nodes().0, 0);
        let mut first = 0;
        while first < self.demands.len() {
            let key @ (region, real_only) = self.demands[first].0;
            let end = first + self.demands[first..].partition_point(|&(other, _)| other == key);
            self.versions.clear();
            self.ids.clear();
            self.edges.clear();
            self.pending.clear();
            self.visited.clear();
            let epoch = region + 1;
            if self.related[region as usize] != epoch {
                regions.related(
                    region,
                    epoch,
                    &mut self.related,
                    &mut self.region_work,
                    budget,
                )?;
            }
            for index in first..end {
                let (_, demand) = self.demands[index];
                self.version(points, demand, budget)?;
            }
            let mut query = Query {
                cx,
                typed,
                proof,
                points,
                places,
                epoch,
                real_only,
            };
            let mut next = 0;
            while next < self.versions.len() {
                self.expand(&mut query, table_index(next)?, budget)?;
                next += 1;
            }
            self.record(facts, budget)?;
            first = end;
        }
        self.walk
            .check_budget("destructor origin type walk budget exhausted")?;
        Ok(())
    }

    fn version(&mut self, points: &Points, demand: Demand, budget: &mut Budget) -> Check<u32> {
        budget.charge(1)?;
        let Demand { entity, at } = demand;
        let start = points.block(at.block).start;
        let search = (entity, at.block.index(), at.point);
        let i = self.definitions.partition_point(|def| key(def) < search);
        let first = i
            .checked_sub(1)
            .and_then(|index| self.definitions.get(index))
            .filter(|&&(owner, block, _)| owner == entity && block == at.block)
            .map_or(start, |&(_, _, point)| point + 1);
        let next = table_index(self.versions.len())?;
        let id = *self.ids.entry((entity, first)).or_insert_with(|| {
            self.versions.push(Version {
                entity,
                block: at.block,
                first,
                end: at.point + 1,
            });
            next
        });
        let version = &mut self.versions[id as usize];
        version.end = version.end.max(at.point + 1);
        if self.versions.len() > MAX_WORDS {
            return Err("destructor origin graph exceeds 500000 versions");
        }
        Ok(id)
    }

    fn expand(&mut self, query: &mut Query<'_>, id: u32, budget: &mut Budget) -> Check<()> {
        let Version {
            entity,
            block,
            first,
            ..
        } = self.versions[id as usize];
        let location = Location {
            block,
            point: first,
        };
        let start = query.points.block(block).start;
        if first == start {
            for (point, pred) in query.points.before(start, block) {
                if query.real_only
                    && matches!(query.cx.blocks()[pred.index()].terminator,
                    Terminator::FalseEdge(real, _) if real != block)
                {
                    continue;
                }
                self.link(
                    query.points,
                    id,
                    Demand {
                        entity,
                        at: Location { block: pred, point },
                    },
                    budget,
                )?;
            }
            return Ok(());
        }
        let block = &query.cx.blocks()[block.index()];
        let kind = query.cx.model.statements(block)[(first - start - 1) as usize].kind;
        let at = Location {
            point: first - 1,
            ..location
        };
        match kind {
            Instruction::Store(Place::Local(_), input) => {
                self.input(query, id, at, input, budget)?;
            }
            Instruction::BindView(_, place) => self.load(query, id, at, place, budget)?,
            Instruction::Eval(value) if entity == query.value_entity(value)? => {
                self.value(query, id, at, value, budget)?;
            }
            // Storage boundaries and whole moves stop the previous version.
            _ => {}
        }
        Ok(())
    }

    fn value(
        &mut self,
        query: &mut Query<'_>,
        id: u32,
        at: Location,
        value: ValueId,
        budget: &mut Budget,
    ) -> Check<()> {
        match query.cx.value(value).kind {
            Rvalue::Borrow(place, _) => {
                for loan in query.places.generated(value)? {
                    budget.charge(1)?;
                    if self.related[query.places.loans[loan as usize].region as usize]
                        == query.epoch
                        && self.visited.insert((id, loan))
                    {
                        self.pending.push((id, loan));
                    }
                }
                // Reborrows also carry the origins of their backing reference.
                self.load(query, id, at, place, budget)?;
            }
            Rvalue::Read(place, _) => self.load(query, id, at, place, budget)?,
            Rvalue::Constrain(input) | Rvalue::Repeat(input) | Rvalue::Cast(_, input) => {
                self.input(query, id, at, input, budget)?;
            }
            Rvalue::Aggregate(index) => {
                let model = query.cx.model;
                let range = &model.aggregates[index as usize].fields;
                for &(_, input) in &model.fields[range.start as usize..range.end as usize] {
                    self.input(query, id, at, input, budget)?;
                }
            }
            Rvalue::Call { args, .. } => {
                for &input in query.cx.arguments(args) {
                    self.input(query, id, at, input, budget)?;
                }
            }
            // Item and constant values cannot contain a loan made in this body.
            _ => {}
        }
        Ok(())
    }

    fn input(
        &mut self,
        query: &Query<'_>,
        id: u32,
        at: Location,
        input: ValueId,
        budget: &mut Budget,
    ) -> Check<()> {
        let ty = query.cx.value(input).ty;
        if self.carries(query, ty, budget)? {
            self.link(
                query.points,
                id,
                Demand {
                    entity: query.value_entity(input)?,
                    at,
                },
                budget,
            )?;
        }
        Ok(())
    }

    fn load(
        &mut self,
        query: &Query<'_>,
        id: u32,
        at: Location,
        mut place: Place,
        budget: &mut Budget,
    ) -> Check<()> {
        while let Place::Projection(projection) = place {
            budget.charge(1)?;
            place = query.cx.model.projection(query.cx.body, projection).base;
        }
        match place {
            Place::Local(local) => {
                let ty = query.cx.model.locals(query.cx.body)[local.index()].ty;
                if self.carries(query, ty, budget)? {
                    self.link(
                        query.points,
                        id,
                        Demand {
                            entity: local.ordinal(),
                            at,
                        },
                        budget,
                    )?;
                }
            }
            Place::Temporary(value) => self.input(query, id, at, value, budget)?,
            _ => {}
        }
        Ok(())
    }

    fn carries(&mut self, query: &Query<'_>, ty: TypeId, budget: &mut Budget) -> Check<bool> {
        budget.charge(1)?;
        if !query.cx.types.has_regions(ty) {
            return Ok(false);
        }
        let free = self.walk.free(query.typed, ty);
        budget.charge(free.len())?;
        Ok(free
            .iter()
            .filter_map(|&region| query.proof.resolve(region))
            .any(|region| self.related[region as usize] == query.epoch))
    }

    fn link(
        &mut self,
        points: &Points,
        dest: u32,
        demand: Demand,
        budget: &mut Budget,
    ) -> Check<()> {
        let source = self.version(points, demand, budget)?;
        self.edges.push((source, dest));
        if self.edges.len() > 2 * MAX_WORDS {
            return Err("destructor origin graph exceeds 1000000 edges");
        }
        Ok(())
    }

    fn record(&mut self, facts: &mut DropFacts, budget: &mut Budget) -> Check<()> {
        budget.charge(self.edges.len())?;
        self.edges.sort_unstable();
        while let Some((version, loan)) = self.pending.pop() {
            budget.charge(1)?;
            if self.visited.len() > MAX_WORDS {
                return Err("destructor origin graph exceeds 500000 live pairs");
            }
            let span = self.versions[version as usize];
            facts.record(loan, span.first..span.end, budget)?;
            let start = self.edges.partition_point(|&(source, _)| source < version);
            for &(_, target) in self.edges[start..]
                .iter()
                .take_while(|&&(source, _)| source == version)
            {
                budget.charge(1)?;
                if self.visited.insert((target, loan)) {
                    self.pending.push((target, loan));
                }
            }
        }
        Ok(())
    }
}

fn key(&(entity, block, point): &(u32, BlockId, u32)) -> (u32, usize, u32) {
    (entity, block.index(), point)
}

struct Query<'a> {
    cx: &'a Context<'a>,
    typed: &'a TypedCrate,
    proof: &'a LoanFacts<'a>,
    points: &'a Points,
    places: &'a Places,
    epoch: u32,
    real_only: bool,
}

impl Query<'_> {
    fn value_entity(&self, input: ValueId) -> Check<u32> {
        table_index(input.index() + self.cx.model.locals(self.cx.body).len())
    }
}
