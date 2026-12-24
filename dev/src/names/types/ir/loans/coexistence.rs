use crate::fasthash::HashMap;

use super::drop_origins::DropFacts;
use super::places::Places;
use super::points::Points;
use super::provenance::{Candidate, Location, Provenance, ReachingDefinition};
use super::regions::Regions;
use super::{Budget, Check, LocalId};

const MAX_PAIRS: usize = 65_536;

// A fresh value can rule out an individual origin of a loan even
// when the loan itself is still live.
#[derive(Clone, Copy)]
pub(super) enum Renewal {
    Call(Location),
    Local(LocalId),
}

// A local or re-evaluated temporary whose overwrite invalidates origins
// reached through the reference it previously held.
#[derive(Clone, Copy)]
pub(super) enum Redefinition {
    Local(LocalId),
    Value(Location),
}

#[derive(Clone, Copy)]
enum Stop<'a> {
    Local(&'a Provenance, LocalId),
    Value(Location),
}

#[derive(Default)]
pub(super) struct Coexistence {
    pairs: HashMap<(u32, u32), bool>,
    seen: Vec<u32>,
    pending: Vec<Location>,
    conditions: Vec<ReachingDefinition>,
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
        (places, provenance): (&Places, &Provenance),
        budget: &mut Budget,
    ) -> Check<bool> {
        let key = (left.min(right), left.max(right));
        if let Some(&exclusive) = self.pairs.get(&key) {
            return Ok(exclusive);
        }
        let issuance = |id: u32| -> Check<_> {
            let loan = &places.loans[id as usize];
            Ok((
                provenance
                    .generation(loan)
                    .ok_or("missing loan generation")?,
                loan.region,
            ))
        };
        let (left_at, left_region) = issuance(left)?;
        let (right_at, right_region) = issuance(right)?;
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

    // A candidate's selected definitions describe one execution path: each
    // read follows its definition with no other definition of that local
    // between them. Each inner read directly feeds the next definition
    // outward. A loan is absent from that path if it was not live at
    // one of those definitions and was never issued after it.
    #[expect(
        clippy::too_many_arguments,
        reason = "the selected definitions and loan generation are checked at the same points using separate region and drop proofs"
    )]
    pub(super) fn excluded_on_path(
        &mut self,
        points: &Points,
        regions: &Regions,
        drops: &DropFacts,
        provenance: &Provenance,
        (candidate, access): (Candidate, Location),
        (generation, renewal): (Location, Option<Renewal>),
        loan: (u32, u32),
        budget: &mut Budget,
    ) -> Check<bool> {
        self.conditions.clear();
        for condition in provenance.candidate_definitions(candidate) {
            budget.charge(1)?;
            self.conditions.push(condition);
        }
        let order = |left, right| points.straight_line_order(left, right);
        // Walk from the access back to the outermost read, then from
        // each definition back to the next inner read.
        let mut end = access;
        for index in (0..self.conditions.len()).rev() {
            let condition = self.conditions[index];
            let issued_since = if order(condition.read, end).is_some_and(std::cmp::Ordering::is_le)
            {
                order(condition.read, generation).is_some_and(std::cmp::Ordering::is_le)
                    && order(generation, end).is_some_and(std::cmp::Ordering::is_lt)
            } else {
                // A later test (for example a slice length) separates the
                // reborrow from this access. Check every predecessor of the
                // conflicting loan, including loop back edges. If none can
                // come from the read, the loan cannot be issued after it.
                condition.read == generation
                    || self.can_reach(points, condition.read, generation, None, budget)?
            };
            if issued_since
                || self.can_reach(
                    points,
                    generation,
                    condition.read,
                    Some(Stop::Local(provenance, condition.local)),
                    budget,
                )?
            {
                return Ok(false);
            }
            // No loan was issued since this local's reaching write.
            // A conflicting origin through the same local could only
            // have borrowed the reference it held before that write.
            if matches!(renewal, Some(Renewal::Local(local)) if condition.local == local) {
                return Ok(true);
            }
            if !self.reaches(
                points,
                regions,
                drops,
                generation,
                condition.definition,
                loan,
                budget,
            )? {
                return Ok(true);
            }
            end = condition.definition;
        }
        // The innermost binding can take its value directly from a
        // returned field. Trace the unique path back to its call. When
        // the loan cannot have been issued since then, the conflicting
        // origin belonged to an earlier evaluation of the call.
        if let Some(Renewal::Call(renewal)) = renewal {
            for _ in 0..points.reached.len() {
                budget.charge(1)?;
                let issued = end.block == generation.block && generation.point < end.point;
                if end.block == renewal.block {
                    return Ok(
                        renewal.point < end.point && (!issued || generation.point < renewal.point)
                    );
                }
                if issued {
                    return Ok(false);
                }
                let mut predecessors = points.before(points.block(end.block).start, end.block);
                let Some((point, block)) = predecessors.next() else {
                    break;
                };
                if predecessors.next().is_some() {
                    break;
                }
                end = Location { block, point };
            }
        }
        Ok(false)
    }

    // Whether the loan issued at `generation` can still be live at `at`.
    pub(super) fn survives_to(
        &mut self,
        points: &Points,
        regions: &Regions,
        drops: &DropFacts,
        (generation, at): (Location, Location),
        loan: (u32, u32),
        budget: &mut Budget,
    ) -> Check<bool> {
        self.reaches(points, regions, drops, generation, at, loan, budget)
    }

    // Whether every path from the loan issued at `generation` to `read`
    // passes a definition of `target`, so that `read` sees a later value.
    pub(super) fn redefined_since(
        &mut self,
        points: &Points,
        provenance: &Provenance,
        (target, read): (Redefinition, Location),
        generation: Location,
        budget: &mut Budget,
    ) -> Check<bool> {
        let stop = match target {
            Redefinition::Local(local) => Stop::Local(provenance, local),
            Redefinition::Value(definition) => Stop::Value(definition),
        };
        Ok(!self.can_reach(points, generation, read, Some(stop), budget)?)
    }

    // Follow the proof graph backwards. When tracing a local or temporary's
    // value, stop at each definition that would replace it.
    fn can_reach(
        &mut self,
        points: &Points,
        from: Location,
        to: Location,
        stop: Option<Stop<'_>>,
        budget: &mut Budget,
    ) -> Check<bool> {
        self.seen.resize(points.reached.len(), 0);
        self.epoch += 1;
        self.pending.clear();
        self.pending.push(to);
        while let Some(at) = self.pending.pop() {
            budget.charge(1)?;
            let start = points.block(at.block).start;
            let definition = match stop {
                Some(Stop::Local(provenance, local)) => provenance.last_definition(local, at),
                Some(Stop::Value(def)) => {
                    (def.block == at.block && def.point < at.point).then_some(def)
                }
                None => None,
            };
            if at.block == from.block
                && from.point < at.point
                && definition.is_none_or(|def| def.point <= from.point)
            {
                return Ok(true);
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
        Ok(false)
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
