//! A completed initializer stays unpublished while another initializer supplies storage.
use super::{Constant, Failure, Machine, WordDuty};
use crate::const_eval::{Progress, Requirement, ReturnTo};

enum WordStep {
    Paid,
    RunInitializer,
    Prepare(Requirement),
}

impl Machine<'_, '_> {
    pub(in crate::const_eval) fn defer_cycle_word(
        &mut self,
        duty: WordDuty,
    ) -> Result<(), Failure> {
        self.charge(1)?;
        // Account for retained entries and the queue's spare capacity.
        let slots = 4 * size_of::<WordDuty>().div_ceil(size_of::<Constant>());
        self.reserve_cells(slots)?;
        let pending = self
            .memory
            .cyclic
            .as_mut()
            .ok_or("cyclic reference needs its publication transaction")?;
        pending
            .words
            .try_reserve(1)
            .map_err(|_| "cyclic reference word queue allocation failed")?;
        pending.words.push_back(duty);
        pending.retained = pending.retained.saturating_add(slots);
        Ok(())
    }

    pub(in crate::const_eval) fn return_into_cycle(
        &mut self,
        index: usize,
        result: Option<Constant>,
    ) -> Result<Option<Progress>, Failure> {
        let Some(pending) = self.memory.cyclic.as_mut() else {
            return Ok(result.map(Progress::Complete));
        };
        if let Some(result) = result
            && pending.terminal.replace((index, result)).is_some()
        {
            return Err("cyclic reference transaction completed two root results".into());
        }
        self.resume_cycle()
    }

    pub(in crate::const_eval) fn resume_cycle_index(&self) -> Option<usize> {
        let pending = self.memory.cyclic.as_ref()?;
        pending
            .terminal
            .map(|(index, _)| index)
            .or_else(|| self.frames.last().map(|frame| frame.body))
    }

    pub(in crate::const_eval) fn resume_cycle(&mut self) -> Result<Option<Progress>, Failure> {
        loop {
            let Some(pending) = self.memory.cyclic.as_ref() else {
                return Ok(None);
            };
            let complete = pending.duties.is_empty();
            if let Some(word) = pending.words.front().copied() {
                match self.resume_cycle_word(word)? {
                    WordStep::Paid => {}
                    WordStep::RunInitializer => return Ok(None),
                    WordStep::Prepare(requirement) => {
                        return Ok(Some(Progress::Prepare(requirement)));
                    }
                }
            } else if let Some((owner, (value, ty), duties)) = self.take_cycle_duties()? {
                self.validate_cycle_contents(owner, ty, value, &duties)?;
            } else if complete {
                return self
                    .commit_cycle_initializers()
                    .map(|result| result.map(|(_, value)| Progress::Complete(value)));
            } else if self.frames.is_empty() {
                return Err("cyclic reference transaction has no initializer to finish".into());
            } else {
                return Ok(None);
            }
        }
    }

    fn resume_cycle_word(&mut self, word: WordDuty) -> Result<WordStep, Failure> {
        if self.check_cycle_word(word)? {
            let pending = self
                .memory
                .cyclic
                .as_mut()
                .ok_or("cyclic reference word lost its transaction")?;
            pending.words.pop_front();
            return Ok(WordStep::Paid);
        }
        let requirement = self
            .waiting
            .take()
            .ok_or("cyclic reference word is waiting without a storage requirement")?;
        if let Requirement::InitializerBody(definition) = requirement
            && let Some(&index) = self.bodies.definitions.get(&definition)
        {
            self.push(index, &[], ReturnTo::CycleStorage)?;
            Ok(WordStep::RunInitializer)
        } else {
            Ok(WordStep::Prepare(requirement))
        }
    }
}
