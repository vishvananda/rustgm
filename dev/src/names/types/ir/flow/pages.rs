//! Many blocks in a wide body inherit almost all their predecessor's
//! state. Keep a dense working row for transfer, sharing unchanged parts
//! between block entries. A recorded page is immutable, even on a backedge.

use super::{Budget, Cell, MAX_CELLS};

const WIDTH: usize = 16;
pub(super) const LIMIT: &str = "scalar initialization state exceeds 4000000 cells";

pub(super) fn use_pages(words: usize, cells: usize) -> bool {
    cells > MAX_CELLS || words > WIDTH && cells > 4096
}

type Page = [Cell; WIDTH];

pub(super) struct Pages {
    stored: Vec<Page>,
    limit: usize,
    entries: Vec<u32>,
    current: Vec<u32>,
    dirty: Vec<bool>,
}

impl Pages {
    pub(super) fn new(
        rows: usize,
        words: usize,
        budget: &mut Budget,
    ) -> Result<Self, &'static str> {
        let width = words.div_ceil(WIDTH);
        let handles = width.checked_mul(rows).ok_or(LIMIT)?;
        // Count four 32-bit indices per 16-byte state cell. The scratch
        // row, dirty markers, zero page and a temporary page count too.
        let cost = words + (handles + 2 * width).div_ceil(4) + WIDTH;
        let limit = MAX_CELLS.checked_sub(cost).ok_or(LIMIT)? / WIDTH;
        if limit == 0 {
            return Err(LIMIT);
        }
        budget.charge(words + handles + WIDTH)?;
        Ok(Self {
            stored: vec![Page::default()],
            limit,
            entries: vec![0; handles],
            current: vec![0; width],
            dirty: vec![false; width],
        })
    }

    pub(super) fn touch(&mut self, word: usize) {
        self.dirty[word / WIDTH] = true;
    }

    pub(super) fn restore(
        &mut self,
        position: usize,
        state: &mut [Cell],
        budget: &mut Budget,
    ) -> Result<(), &'static str> {
        let width = self.current.len();
        budget.charge(width)?;
        let offset = width * position;
        for (i, part) in state.chunks_mut(WIDTH).enumerate() {
            let index = self.entries[offset + i];
            // The diagnostic sweep also writes to scratch, but never
            // publishes the resulting pages.
            if self.dirty[i] || self.current[i] != index {
                budget.charge(part.len())?;
                part.copy_from_slice(&self.stored[index as usize][..part.len()]);
                self.current[i] = index;
                self.dirty[i] = false;
            }
        }
        Ok(())
    }

    pub(super) fn finish(
        &mut self,
        state: &[Cell],
        budget: &mut Budget,
    ) -> Result<(), &'static str> {
        budget.charge(self.current.len())?;
        for (i, part) in state.chunks(WIDTH).enumerate() {
            if !self.dirty[i] {
                continue;
            }
            self.dirty[i] = false;
            budget.charge(part.len())?;
            if self.stored[self.current[i] as usize][..part.len()] != *part {
                let mut page = Page::default();
                page[..part.len()].copy_from_slice(part);
                self.current[i] = self.save(page, budget)?;
            }
        }
        Ok(())
    }

    fn save(&mut self, page: Page, budget: &mut Budget) -> Result<u32, &'static str> {
        let count = self.stored.len();
        if count >= self.limit {
            return Err(LIMIT);
        }
        budget.charge(WIDTH)?;
        if count == self.stored.capacity() {
            self.stored.reserve_exact(count.min(self.limit - count));
        }
        self.stored.push(page);
        u32::try_from(count).map_err(|_| LIMIT)
    }

    pub(super) fn merge(
        &mut self,
        position: usize,
        reached: bool,
        budget: &mut Budget,
    ) -> Result<bool, &'static str> {
        let width = self.current.len();
        let offset = position * width;
        budget.charge(width)?;
        if !reached {
            self.entries[offset..offset + width].copy_from_slice(&self.current);
            return Ok(true);
        }
        let mut changed = false;
        for i in 0..width {
            let stored = self.entries[offset + i];
            let incoming = self.current[i];
            if stored == incoming {
                continue;
            }
            budget.charge(WIDTH)?;
            let mut merged = self.stored[stored as usize];
            for (cell, other) in merged.iter_mut().zip(&self.stored[incoming as usize]) {
                *cell = cell.merge(*other);
            }
            if merged != self.stored[stored as usize] {
                changed = true;
                self.entries[offset + i] = if merged == self.stored[incoming as usize] {
                    incoming
                } else {
                    self.save(merged, budget)?
                };
            }
        }
        Ok(changed)
    }
}
