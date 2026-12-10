//! Exclusive exporter queries retain attempted costs on success and failure.
use super::Stage;
use crate::support::{crates, retained::Payment};
use std::{
    cell::Cell,
    collections::HashMap,
    hash::{BuildHasher, Hash},
};
#[cfg(test)]
#[path = "../../../../tests/invariants/publication_budget.rs"]
mod tests;

const BUDGET_EXCEEDED: &str = "source export retained and scratch budget exceeded";

/// Live work, retained-capacity and scratch high-water counters for one export.
pub(super) struct Budget {
    pub(super) steps: usize,
    pub(super) bytes: usize,
    pub(super) scratch: usize,
    pub(super) retired_workspace_peak: usize,
}

impl Budget {
    pub(super) const fn new(bytes: usize) -> Self {
        Self {
            steps: 0,
            bytes,
            scratch: 0,
            retired_workspace_peak: 0,
        }
    }

    pub(super) fn charge(&mut self, count: usize) -> Result<(), &'static str> {
        self.steps = self.steps.saturating_add(count);
        if self.steps > crates::MAX_COMPONENTS {
            return Err("source export work budget exceeded");
        }
        Ok(())
    }

    pub(super) fn reserve(&mut self, bytes: usize) -> Result<(), &'static str> {
        self.charge(1)?;
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes.saturating_add(self.scratch) > crates::MAX_BYTES {
            return Err(BUDGET_EXCEEDED);
        }
        Ok(())
    }

    pub(super) fn scratch(&mut self, bytes: usize) -> Result<(), &'static str> {
        self.charge(1)?;
        self.scratch = self.scratch.max(bytes);
        if self.bytes.saturating_add(self.scratch) > crates::MAX_BYTES {
            return Err(BUDGET_EXCEEDED);
        }
        Ok(())
    }

    pub(super) fn release_temporary(&mut self, bytes: usize) -> Result<(), &'static str> {
        self.retired_workspace_peak = self
            .retired_workspace_peak
            .max(self.bytes.saturating_add(self.scratch));
        self.bytes = self
            .bytes
            .checked_sub(bytes)
            .ok_or("source export retired an unpaid workspace")?;
        Ok(())
    }

    /// Pre-check growth against the combined budget, reserve `additional` slots
    /// on `values`, and charge the exact capacity increase in bytes.
    pub(super) fn grow_vec<T>(
        &mut self,
        values: &mut Vec<T>,
        additional: usize,
    ) -> Result<(), &'static str> {
        self.charge(1)?;
        let element = size_of::<T>();
        let before = values.capacity();
        let needed = values.len().saturating_add(additional);
        if element == 0 || needed <= before {
            return Ok(());
        }
        let minimum = if element == 1 { 8 } else { 4 };
        let planned = needed
            .saturating_mul(2)
            .max(minimum)
            .saturating_sub(before)
            .saturating_mul(element);
        if self
            .bytes
            .saturating_add(planned)
            .saturating_add(self.scratch)
            > crates::MAX_BYTES
        {
            return Err(BUDGET_EXCEEDED);
        }
        values
            .try_reserve(additional)
            .map_err(|_| BUDGET_EXCEEDED)?;
        let delta = values
            .capacity()
            .saturating_sub(before)
            .saturating_mul(element);
        self.reserve(delta)
    }

    /// Pre-allocate an exact known count and charge the actual capacity increase.
    pub(super) fn reserve_vec_exact<T>(
        &mut self,
        values: &mut Vec<T>,
        additional: usize,
    ) -> Result<(), &'static str> {
        self.charge(1)?;
        let element = size_of::<T>();
        let before = values.capacity();
        let needed = values.len().saturating_add(additional);
        if element == 0 || needed <= before {
            return Ok(());
        }
        let planned = needed.saturating_sub(before).saturating_mul(element);
        if self
            .bytes
            .saturating_add(planned)
            .saturating_add(self.scratch)
            > crates::MAX_BYTES
        {
            return Err(BUDGET_EXCEEDED);
        }
        values
            .try_reserve_exact(additional)
            .map_err(|_| BUDGET_EXCEEDED)?;
        let delta = values
            .capacity()
            .saturating_sub(before)
            .saturating_mul(element);
        self.reserve(delta)
    }

    /// Pre-check growth against the combined budget, reserve `additional`
    /// entries on `values`, and charge the exact entry-capacity increase.
    pub(super) fn grow_map<K: Eq + Hash, V, S: BuildHasher>(
        &mut self,
        values: &mut HashMap<K, V, S>,
        additional: usize,
    ) -> Result<(), &'static str> {
        self.charge(1)?;
        let before = values.capacity();
        let needed = values.len().saturating_add(additional);
        if needed <= before {
            return Ok(());
        }
        let entry = size_of::<(K, V)>();
        let planned = needed
            .saturating_mul(2)
            .max(4)
            .saturating_sub(before)
            .saturating_mul(entry);
        if self
            .bytes
            .saturating_add(planned)
            .saturating_add(self.scratch)
            > crates::MAX_BYTES
        {
            return Err(BUDGET_EXCEEDED);
        }
        values
            .try_reserve(additional)
            .map_err(|_| BUDGET_EXCEEDED)?;
        let delta = values
            .capacity()
            .saturating_sub(before)
            .saturating_mul(entry);
        self.reserve(delta)
    }
}

impl Stage {
    pub(crate) fn paying<R>(
        &mut self,
        query: impl FnOnce(Payment<'_>) -> Result<R, &'static str>,
    ) -> Result<R, &'static str> {
        let steps = Cell::new(self.budget.steps);
        let bytes = Cell::new(self.budget.bytes);
        let scratch = self.budget.scratch;
        let pay = |work: usize, storage: usize| {
            steps.set(
                steps
                    .get()
                    .saturating_add(work)
                    .saturating_add(usize::from(storage != 0)),
            );
            bytes.set(bytes.get().saturating_add(storage));
            if steps.get() > crates::MAX_COMPONENTS {
                return Err("source export work budget exceeded");
            }
            if bytes.get().saturating_add(scratch) > crates::MAX_BYTES {
                return Err(BUDGET_EXCEEDED);
            }
            Ok(())
        };
        let result = query(&pay);
        self.budget.steps = steps.get();
        self.budget.bytes = bytes.get();
        result
    }
}
