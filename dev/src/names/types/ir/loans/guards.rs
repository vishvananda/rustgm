use crate::fasthash::HashMap;
use crate::names::types::ir::table_index;
use std::collections::hash_map::Entry;
use std::ops::Range;

use super::places::Step;
use super::points::Points;
use super::provenance::{Candidate, Location, Provenance, split_address};
use super::{BlockId, Budget, Check, Context, PathId, Place, Places, ProjectionKind, Root};

#[derive(Default)]
struct GuardEntry {
    indirect_target: bool,
    resolved: bool,
}

// The ownership walk identifies accesses between a guard's start and use.
// Resolve its protected places at entry and each write at its own CFG point.
#[derive(Default)]
pub(in crate::names::types::ir) struct BorrowedGuards {
    places: Places,
    points: Points,
    provenance: Provenance,
    candidates: Vec<Candidate>,
    raw: Vec<(Root, PathId, bool)>,
    resolved: Vec<(Root, PathId, bool)>,
    prefixes: HashMap<PathId, Range<u32>>,
    prefix_paths: Vec<PathId>,
    suffix: Vec<Step>,
    entry: Option<(BlockId, u32)>,
    entry_state: GuardEntry,
    projected: bool,
    indexed: bool,
    budget: Option<Budget>,
}

impl BorrowedGuards {
    pub(in crate::names::types::ir) fn start(&mut self, cx: &Context<'_>, enabled: bool) {
        self.projected = false;
        self.indexed = false;
        self.entry = None;
        self.budget = (enabled
            && cx.model.projections[cx.body.projections.indices()]
                .iter()
                .any(|p| matches!(p.kind, ProjectionKind::Dereference { .. })))
        .then_some(Budget(32_000_000));
    }

    pub(in crate::names::types::ir) fn active(&self) -> bool {
        self.budget.is_some()
    }

    pub(in crate::names::types::ir) fn modifies(
        &mut self,
        cx: &Context<'_>,
        place: Place,
        at: (BlockId, u32),
        entry: (BlockId, u32),
        tests: &[Place],
        bindings: &[Place],
    ) -> Check<bool> {
        let Some(mut budget) = self.budget.take() else {
            return Ok(false);
        };
        let result = self.check(cx, place, at, entry, tests, bindings, &mut budget);
        self.budget = Some(budget);
        result
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "guard entry and actual access points differ and require separate binding and test evidence"
    )]
    fn check(
        &mut self,
        cx: &Context<'_>,
        place: Place,
        at: (BlockId, u32),
        entry: (BlockId, u32),
        tests: &[Place],
        bindings: &[Place],
        budget: &mut Budget,
    ) -> Check<bool> {
        if tests.is_empty() && bindings.is_empty() {
            return Ok(false);
        }
        if !self.projected {
            self.places.projections(cx, budget)?;
            self.projected = true;
        }
        if self.entry != Some(entry) {
            self.entry = Some(entry);
            self.raw.clear();
            self.resolved.clear();
            self.entry_state.indirect_target = false;
            self.entry_state.resolved = false;
            for (protected, metadata) in [(tests, true), (bindings, false)] {
                for &target in protected {
                    budget.charge(1)?;
                    let target = self.places.intern(target);
                    self.entry_state.indirect_target |= self.places[target].dereference
                        || self.places.has_guard_origins(cx, target);
                    self.raw.push((self.places[target].root, target, metadata));
                }
            }
            self.raw.sort_unstable();
            self.raw.dedup();
        }
        let path = self.places.intern(place);
        if overlaps_guard(&self.places, path, &self.raw, true, budget)? {
            return Ok(true);
        }
        let through_reference =
            self.places[path].dereference || self.places.has_guard_origins(cx, path);
        if !through_reference && !self.entry_state.indirect_target {
            return Ok(false);
        }
        if !self.indexed {
            self.points.build(cx.blocks())?;
            self.provenance.index(cx, &self.points, budget)?;
            self.indexed = true;
        }
        if !self.points.reached[entry.0.index()] || !self.points.reached[at.0.index()] {
            return Ok(false);
        }
        if !self.entry_state.resolved {
            self.resolve_protected(cx, guard_location(cx, &self.points, entry), budget)?;
            self.entry_state.resolved = true;
        }
        if !through_reference {
            return overlaps_guard(&self.places, path, &self.resolved, false, budget);
        }
        self.provenance.resolve(
            cx,
            &self.points,
            &mut self.places,
            path,
            guard_location(cx, &self.points, at),
            budget,
            &mut self.candidates,
        )?;
        for candidate in &self.candidates {
            if overlaps_guard(&self.places, candidate.path, &self.resolved, false, budget)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn resolve_protected(
        &mut self,
        cx: &Context<'_>,
        entry: Location,
        budget: &mut Budget,
    ) -> Check<()> {
        self.prefixes.clear();
        self.prefix_paths.clear();
        for &(_, target, metadata) in &self.raw {
            self.suffix.clear();
            // Fields and indices below one dereference share its reaching
            // definitions at guard entry.
            let prefix = if self.places[target].dereference {
                let (_, prefix) = split_address(&self.places, target, &mut self.suffix, budget)?;
                prefix
            } else if self.places.has_guard_origins(cx, target) {
                target
            } else {
                self.resolved
                    .push((self.places[target].root, target, metadata));
                continue;
            };
            let paths = match self.prefixes.entry(prefix) {
                Entry::Occupied(entry) => entry.get().clone(),
                Entry::Vacant(missing) => {
                    self.provenance.resolve(
                        cx,
                        &self.points,
                        &mut self.places,
                        prefix,
                        entry,
                        budget,
                        &mut self.candidates,
                    )?;
                    let start = table_index(self.prefix_paths.len())?;
                    self.prefix_paths
                        .extend(self.candidates.iter().map(|candidate| candidate.path));
                    missing
                        .insert(start..table_index(self.prefix_paths.len())?)
                        .clone()
                }
            };
            for &prefix in &self.prefix_paths[paths.start as usize..paths.end as usize] {
                budget.charge(1 + self.suffix.len())?;
                let mut path = prefix;
                for &step in self.suffix.iter().rev() {
                    path = self.places.project(path, step);
                }
                self.resolved.push((self.places[path].root, path, metadata));
            }
        }
        self.resolved.sort_unstable();
        self.resolved.dedup();
        Ok(())
    }
}

fn guard_location(
    cx: &Context<'_>,
    points: &Points,
    (block, statement): (BlockId, u32),
) -> Location {
    Location {
        block,
        point: points.block(block).start + statement - cx.blocks()[block.index()].statements.start,
    }
}

fn overlaps_guard(
    places: &Places,
    path: PathId,
    protected: &[(Root, PathId, bool)],
    raw: bool,
    budget: &mut Budget,
) -> Check<bool> {
    budget.charge(1)?;
    let root = places[path].root;
    let start = protected.partition_point(|&(other, _, _)| other < root);
    for &(other, target, metadata) in &protected[start..] {
        if other != root {
            break;
        }
        budget.charge(1)?;
        if !raw || places[path].dereference || places[target].dereference {
            let (access, loan) = if metadata {
                (target, path)
            } else {
                (path, target)
            };
            if places.overlaps(access, loan, true, metadata, budget)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
