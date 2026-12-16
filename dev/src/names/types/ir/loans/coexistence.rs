use crate::fasthash::HashMap;

use super::drop_origins::DropFacts;
use super::points::Points;
use super::provenance::{Location, Provenance, ReachingDefinition};
use super::regions::Regions;
use super::{Budget, Check};

const MAX_PAIRS: usize = 65_536;

#[derive(Default)]
pub(super) struct Coexistence {
    pairs: HashMap<(u32, u32), bool>,
    seen: Vec<u32>,
    pending: Vec<Location>,
    epoch: u32,
}

impl Coexistence {
    pub(super) fn clear(&mut self) {
        self.pairs.clear();
        self.seen.clear();
        self.epoch = 0;
    }

    pub(super) fn exclusive(
        &mut self,
        points: &Points,
        regions: &Regions,
        drops: &DropFacts,
        (left, right): (u32, u32),
        [(left_at, left_region), (right_at, right_region)]: [(Location, u32); 2],
        budget: &mut Budget,
    ) -> Check<bool> {
        let key = (left.min(right), left.max(right));
        if let Some(&exclusive) = self.pairs.get(&key) {
            return Ok(exclusive);
        }
        // To coexist, the earlier loan must survive to the later generation.
        // Predecessors include the imaginary edges of the proof CFG.
        let exclusive = !self.reaches(
            points,
            regions,
            drops,
            left_at,
            right_at,
            (left, left_region),
            budget,
        )? && !self.reaches(
            points,
            regions,
            drops,
            right_at,
            left_at,
            (right, right_region),
            budget,
        )?;
        if self.pairs.len() < MAX_PAIRS {
            self.pairs.insert(key, exclusive);
        }
        Ok(exclusive)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the reaching definition and loan generation must be checked at the same point using separate region and drop proofs"
    )]
    pub(super) fn exclusive_definition(
        &mut self,
        points: &Points,
        regions: &Regions,
        drops: &DropFacts,
        provenance: &Provenance,
        condition: ReachingDefinition,
        generation: Location,
        loan: (u32, u32),
        budget: &mut Budget,
    ) -> Check<bool> {
        // A loan can coexist if it was live when the chosen definition
        // happened, or was issued afterwards with that definition in scope.
        if self.reaches(
            points,
            regions,
            drops,
            generation,
            condition.definition,
            loan,
            budget,
        )? {
            return Ok(false);
        }
        self.seen.resize(points.reached.len(), 0);
        self.epoch += 1;
        self.pending.clear();
        self.pending.push(condition.read);
        while let Some(at) = self.pending.pop() {
            budget.charge(1)?;
            let start = points.block(at.block).start;
            let definition = provenance.last_definition(condition.local, at);
            if at.block == generation.block
                && generation.point < at.point
                && definition.is_none_or(|def| def.point < generation.point)
            {
                return Ok(false);
            }
            if definition.is_none() {
                for (point, block) in points.before(start, at.block) {
                    budget.charge(1)?;
                    let visited = &mut self.seen[block.index()];
                    if *visited != self.epoch {
                        *visited = self.epoch;
                        self.pending.push(Location { block, point });
                    }
                }
            }
        }
        Ok(true)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the reachability search shares one work budget across point, region and drop queries for both endpoints"
    )]
    fn reaches(
        &mut self,
        points: &Points,
        regions: &Regions,
        drops: &DropFacts,
        from: Location,
        to: Location,
        (loan, region): (u32, u32),
        budget: &mut Budget,
    ) -> Check<bool> {
        if from == to {
            return Ok(true);
        }
        if !regions.loan_at(drops, loan, region, to.point) {
            return Ok(false);
        }
        self.seen.resize(points.reached.len(), 0);
        self.epoch += 1;
        self.pending.clear();
        self.pending.push(to);
        while let Some(Location { block, point }) = self.pending.pop() {
            budget.charge(1)?;
            let start = points.block(block).start;
            if block == from.block && from.point < point {
                if regions.covers(drops, loan, region, from.point + 1, point, budget)? {
                    return Ok(true);
                }
                continue;
            }
            if regions.covers(drops, loan, region, start, point, budget)? {
                for (point, block) in points.before(start, block) {
                    budget.charge(1)?;
                    let visited = &mut self.seen[block.index()];
                    if *visited != self.epoch {
                        *visited = self.epoch;
                        self.pending.push(Location { block, point });
                    }
                }
            }
        }
        Ok(false)
    }
}
