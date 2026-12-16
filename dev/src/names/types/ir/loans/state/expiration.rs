use super::{Budget, Check, Masks, Word};
use crate::names::types::ir::table_index;

pub(super) struct Expirations {
    word: u32,
    heads: [u32; 64],
    events: Vec<(u32, u32)>,
}

impl Default for Expirations {
    fn default() -> Self {
        Self {
            word: u32::MAX,
            heads: [0; 64],
            events: Vec::new(),
        }
    }
}

impl Expirations {
    pub(super) fn start_block(&mut self) {
        self.word = u32::MAX;
    }

    pub(super) fn refresh(
        &mut self,
        row: &[Word],
        masks: &[Masks],
        point: u32,
        budget: &mut Budget,
        mut bits: impl FnMut(u32) -> u64,
    ) -> Check<()> {
        let word = point / 64;
        if self.word == word {
            return Ok(());
        }
        self.word = word;
        self.heads.fill(0);
        self.events.clear();
        // Within a point word, a live loan stays in the state until its
        // first zero bit. A later one bit cannot resurrect the loan.
        for entry in row {
            let mut live = entry.live & !masks[entry.index as usize].whole_body;
            budget.charge(live.count_ones() as usize + 1)?;
            while live != 0 {
                let loan = entry.index * 64 + live.trailing_zeros();
                live &= live - 1;
                self.schedule(loan, point, bits(loan))?;
            }
        }
        Ok(())
    }

    pub(super) fn schedule(&mut self, loan: u32, point: u32, word: u64) -> Check<()> {
        let unset = !word & (u64::MAX << (point % 64));
        if unset != 0 {
            let index = unset.trailing_zeros() as usize;
            self.events.push((loan, self.heads[index]));
            self.heads[index] = table_index(self.events.len())?;
        }
        Ok(())
    }

    pub(super) fn expire(
        &mut self,
        row: &mut Vec<Word>,
        point: u32,
        budget: &mut Budget,
    ) -> Check<()> {
        let mut event = self.heads[point as usize % 64];
        while event != 0 {
            budget.charge(1)?;
            let (loan, next) = self.events[event as usize - 1];
            let index = loan / 64;
            if let Ok(at) = row.binary_search_by_key(&index, |word| word.index) {
                let bit = 1 << (loan % 64);
                let word = &mut row[at];
                word.live &= !bit;
                word.activated &= !bit;
                if word.live == 0 {
                    row.remove(at);
                }
            }
            event = next;
        }
        Ok(())
    }
}
