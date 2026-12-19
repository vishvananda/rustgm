//! Block-entry states of the slots that cross blocks, kept sparse.
//!
//! A slot's state at a block entry is the set of EMPTY and FULL over the
//! paths reaching it, or 0 where no path carries one (an unreached block, or
//! a variant field an edge drops). A slot is EMPTY outside the blocks between
//! its value's initialization and its move or storage end, so a reached block
//! lists only the slots whose entry state is not EMPTY. Entry, exit and join
//! then cost the values a block actually holds. A match with many arms no
//! longer carries every arm's bindings through every other arm's blocks.

use std::cmp::Ordering;
use std::ops::Range;

use super::{BUDGET, BlockId, EMPTY, STORAGE};
use crate::names::types::ir::table_index;

/// The variant fields a branch edge contributes no state for: the other
/// variants' fields where the test succeeds, and the tested variant's where
/// it fails.
pub(super) struct Dropped {
    all: Range<usize>,
    active: Range<usize>,
    taken: bool,
}

impl Dropped {
    pub(super) fn new(all: Range<usize>, active: Range<usize>, taken: bool) -> Self {
        Self { all, active, taken }
    }

    fn contains(&self, slot: usize) -> bool {
        self.all.contains(&slot) && self.active.contains(&slot) != self.taken
    }
}

#[derive(Default)]
pub(super) struct BlockStates {
    /// Each reached block's entry states that are not EMPTY, by slot.
    rows: Vec<Vec<(u32, u8)>>,
    reached: Vec<bool>,
    tracked: Vec<bool>,
    /// The exit states of the block last left, in the same form.
    exit: Vec<(u32, u8)>,
    merged: Vec<(u32, u8)>,
    stored: usize,
}

impl BlockStates {
    /// Forget every block for a body of `blocks` blocks whose `slots` states
    /// include the cross-block `tracked` ones.
    pub(super) fn reset(&mut self, blocks: usize, slots: usize, tracked: &[usize]) {
        self.rows.truncate(blocks);
        for row in &mut self.rows {
            row.clear();
        }
        self.rows.resize_with(blocks, Vec::new);
        self.reached.clear();
        self.reached.resize(blocks, false);
        self.tracked.clear();
        self.tracked.resize(slots, false);
        for &slot in tracked {
            self.tracked[slot] = true;
        }
        self.stored = 0;
    }

    /// The entry block starts with every slot EMPTY.
    pub(super) fn reach(&mut self, entry: BlockId) {
        self.reached[entry.index()] = true;
    }

    pub(super) fn reached(&self, block: BlockId) -> bool {
        self.reached[block.index()]
    }

    /// Load `block`'s entry states into `current`. The tracked slots written
    /// since the previous entry first return to EMPTY; the loaded ones are
    /// then recorded as written, so the next entry resets them in turn.
    pub(super) fn enter(
        &self,
        block: BlockId,
        current: &mut [u8],
        written: &mut Vec<usize>,
    ) -> std::result::Result<(), &'static str> {
        for slot in written.drain(..) {
            if self.tracked[slot] {
                current[slot] = EMPTY;
            }
        }
        if !self.reached.get(block.index()).copied().unwrap_or(false) {
            return Err("missing destruction state row");
        }
        for &(slot, state) in &self.rows[block.index()] {
            current[slot as usize] = state;
            written.push(slot as usize);
        }
        Ok(())
    }

    /// Record the exit states of the block whose entry and writes are in
    /// `written`; every other tracked slot leaves it EMPTY.
    pub(super) fn leave(
        &mut self,
        current: &[u8],
        written: &[usize],
        work: &mut usize,
    ) -> std::result::Result<(), &'static str> {
        *work = work.checked_sub(written.len() + 1).ok_or(BUDGET)?;
        self.exit.clear();
        for &slot in written {
            if self.tracked[slot] {
                self.exit.push((table_index(slot)?, 0));
            }
        }
        self.exit.sort_unstable_by_key(|&(slot, _)| slot);
        self.exit.dedup_by_key(|&mut (slot, _)| slot);
        for (slot, state) in &mut self.exit {
            *state = current[*slot as usize];
        }
        self.exit.retain(|&(_, state)| state != EMPTY);
        Ok(())
    }

    /// Join the last exit states into `next`'s entry along an edge that
    /// drops the `dropped` variant fields. Returns whether the entry changed.
    pub(super) fn join(
        &mut self,
        next: BlockId,
        dropped: Option<&Dropped>,
        work: &mut usize,
    ) -> std::result::Result<bool, &'static str> {
        let skip = |slot: usize| dropped.is_some_and(|dropped| dropped.contains(slot));
        let index = next.index();
        self.merged.clear();
        if self.reached[index] {
            let old = &self.rows[index];
            *work = work
                .checked_sub(old.len() + self.exit.len() + 1)
                .ok_or(BUDGET)?;
            merge(old, &self.exit, skip, &mut self.merged);
            if self.merged == *old {
                return Ok(false);
            }
        } else {
            // An unreached block holds 0 everywhere. The edge's states replace
            // it, except where the edge drops a field and it stays 0.
            let fields = dropped.map_or(0..0, |dropped| dropped.all.clone());
            *work = work
                .checked_sub(self.exit.len() + fields.len() + 1)
                .ok_or(BUDGET)?;
            let mut exit = self
                .exit
                .iter()
                .copied()
                .filter(|&(slot, _)| !skip(slot as usize))
                .peekable();
            for slot in fields {
                if !self.tracked.get(slot).copied().unwrap_or(false) || !skip(slot) {
                    continue;
                }
                let slot = table_index(slot)?;
                while let Some(entry) = exit.next_if(|&(other, _)| other < slot) {
                    self.merged.push(entry);
                }
                self.merged.push((slot, 0));
            }
            self.merged.extend(exit);
            self.reached[index] = true;
        }
        std::mem::swap(&mut self.rows[index], &mut self.merged);
        self.stored = self.stored + self.rows[index].len() - self.merged.len();
        if self.stored * size_of::<(u32, u8)>() > STORAGE {
            return Err(BUDGET);
        }
        Ok(true)
    }
}

/// OR `exit` into the entry `old` of a reached block, both sparse against
/// EMPTY. A dropped slot keeps its old state.
fn merge(
    old: &[(u32, u8)],
    exit: &[(u32, u8)],
    skip: impl Fn(usize) -> bool,
    merged: &mut Vec<(u32, u8)>,
) {
    let (mut next_old, mut next_exit) = (0, 0);
    loop {
        let (slot, before, incoming) = match (old.get(next_old), exit.get(next_exit)) {
            (None, None) => break,
            (Some(&(slot, before)), None) => {
                next_old += 1;
                (slot, before, EMPTY)
            }
            (None, Some(&(slot, incoming))) => {
                next_exit += 1;
                (slot, EMPTY, incoming)
            }
            (Some(&(slot, before)), Some(&(other, incoming))) => match slot.cmp(&other) {
                Ordering::Less => {
                    next_old += 1;
                    (slot, before, EMPTY)
                }
                Ordering::Greater => {
                    next_exit += 1;
                    (other, EMPTY, incoming)
                }
                Ordering::Equal => {
                    next_old += 1;
                    next_exit += 1;
                    (slot, before, incoming)
                }
            },
        };
        let state = if skip(slot as usize) {
            before
        } else {
            before | incoming
        };
        if state != EMPTY {
            merged.push((slot, state));
        }
    }
}
