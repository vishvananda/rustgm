use super::{Edge, Node, Proof, Range, RegionFact, Site};

struct Requirement {
    slot: usize,
    edge: Edge,
    source: Site,
}

pub(in crate::names::types) struct BorrowSlots {
    variables: Vec<RegionFact>,
    ranges: Vec<Range<usize>>,
    requirements: Vec<Requirement>,
}

impl Proof {
    pub(in crate::names::types) fn borrow_slots(
        &self,
        facts: &[RegionFact],
    ) -> Option<BorrowSlots> {
        if self.overflow
            || self.universals != 0
            || self.universes != 0
            || self.nodes.len() != self.variables as usize + 2
            || !self.nodes[2..]
                .iter()
                .all(|&node| node == Node::Variable(0))
            || !self.closure_inputs.is_empty()
            || self.unopened_quantifier.is_some()
            || !self.assumptions.is_empty()
            || !self.capabilities.is_empty()
        {
            return None;
        }
        let variables: Vec<_> = facts
            .iter()
            .copied()
            .filter(|fact| matches!(fact, RegionFact::Variable { .. }))
            .collect();
        let mut ends: Vec<_> = (1..=variables.len()).collect();
        let mut requirements = Vec::new();
        for (&edge, &source) in self.requirements.iter().zip(&self.causes) {
            let low = edge.longer.min(edge.shorter);
            let high = edge.longer.max(edge.shorter);
            let last = high.checked_sub(2)? as usize;
            if low >= 2 {
                let first = (low - 2) as usize;
                ends[first] = ends[first].max(last + 1);
                requirements.push(Requirement {
                    slot: first,
                    edge,
                    source,
                });
            } else if edge.shorter != 1 {
                // Proof::start_at already installs the bound to local storage.
                requirements.push(Requirement {
                    slot: last,
                    edge,
                    source,
                });
            }
        }
        requirements.sort_unstable_by_key(|row| row.slot);
        let mut ranges = Vec::new();
        let mut start = 0;
        let mut end = 0;
        for (slot, limit) in ends.into_iter().enumerate() {
            if slot == end && slot != start {
                ranges.push(start..end);
                start = slot;
            }
            end = end.max(limit);
        }
        if start < end {
            ranges.push(start..end);
        }
        Some(BorrowSlots {
            variables,
            ranges,
            requirements,
        })
    }
}

impl BorrowSlots {
    pub(in crate::names::types) fn open(&self, proof: &mut Proof, requested: Range<usize>) -> bool {
        if requested.is_empty() {
            proof.start_at(0, 0, 0, &[]);
            return true;
        }
        if requested.end > self.variables.len() {
            return false;
        }
        // Include every slot linked by a coercion, even when only one side
        // appears directly in this generated body's checked storage.
        let first = self
            .ranges
            .partition_point(|range| range.end <= requested.start);
        let last = self
            .ranges
            .partition_point(|range| range.end < requested.end);
        let start = self.ranges[first].start;
        let end = self.ranges[last].end;
        let Ok(offset) = u32::try_from(start) else {
            return false;
        };
        proof.start_at(0, 0, offset, &self.variables[start..end]);
        let first = self.requirements.partition_point(|row| row.slot < start);
        let last = self.requirements.partition_point(|row| row.slot < end);
        let local = |node| if node >= 2 { node - offset } else { node };
        for row in &self.requirements[first..last] {
            proof.require(local(row.edge.longer), local(row.edge.shorter), row.source);
        }
        true
    }
}
