use super::{Evaluation, HashMap, HashSet, Missing, Result, ranks};
use crate::names::types::patterns::{DeferredRange, LimitValue};

#[derive(Default)]
pub(super) struct Ranges {
    indexed: usize,
    last: Option<u32>,
    pending: HashMap<u32, usize>,
    completed: HashMap<u32, ranks::Ranks>,
    active: HashSet<u32>,
}

impl Evaluation<'_, '_> {
    pub(super) fn resolving_pattern_range(&self) -> bool {
        self.pattern_ranges
            .as_ref()
            .is_some_and(|work| !work.active.is_empty())
    }

    pub(super) fn resolve_pattern_range(&mut self, id: u32) -> Result<ranks::Ranks> {
        let patterns = &self.checker.typed.patterns;
        if patterns.deferred_ranges.is_empty() {
            return Ok(patterns.ranges[id as usize]);
        }
        let work = self.pattern_ranges.get_or_insert_with(Box::default);
        if let Some(&range) = work.completed.get(&id) {
            return Ok(range);
        }
        let rows = &patterns.deferred_ranges;
        if work.indexed != 0 && rows.get(work.indexed - 1).map(|row| row.range) != work.last {
            work.pending.clear();
            work.indexed = 0;
        }
        work.pending.extend(
            rows.iter()
                .enumerate()
                .skip(work.indexed)
                .map(|(index, row)| (row.range, index)),
        );
        work.indexed = rows.len();
        work.last = rows.last().map(|row| row.range);
        let Some(&index) = work.pending.get(&id) else {
            return Ok(patterns.ranges[id as usize]);
        };
        let pending: DeferredRange = rows[index];
        if work.active.contains(&id) {
            return Err(self.checker.error(
                pending.source,
                "cycle in enum discriminant or constant dependencies",
            ));
        }
        if work.active.len() >= 128 {
            return Err(self
                .checker
                .error(pending.source, "constant execution frame limit exceeded"));
        }
        work.active.insert(id);
        let graph = self.checker.graph;
        let range = pending.complete(graph, |value| match value {
            LimitValue::Rank(rank) => Ok(rank),
            LimitValue::Constant(source, def) => {
                let (value, _) = self.pattern_constant(source, def)?;
                ranks::rank(pending.primitive, value.bits()).ok_or_else(|| {
                    graph.type_diagnostic(source, "NaN is not a valid pattern value")
                })
            }
        });
        let work = self
            .pattern_ranges
            .as_mut()
            .ok_or(Missing("pattern ranges"))?;
        work.active.remove(&id);
        let range = range?;
        work.completed.insert(id, range);
        Ok(range)
    }
}
