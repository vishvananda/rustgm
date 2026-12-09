//! Backedges retain addresses immediately but seal content-dependent validity before publication.
use super::{Constant, Failure, Machine, memory::BytePlace};
use crate::{
    body::ir::BodyOrigin,
    resolve::model::DefId,
    sema::{
        inline_constants::InlineInstance,
        values::{Instance, Reader},
    },
    support::hash::{HashMap, HashSet},
    types::TypeId,
};
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Definition(DefId),
    Associated(Instance),
    Inline(BodyOrigin),
    Anonymous(InlineInstance, TypeId),
}

#[derive(Clone, Copy)]
pub(super) enum Publication {
    Definition(DefId),
    Associated {
        instance: Instance,
        result: TypeId,
        source: bool,
    },
    Inline(BodyOrigin),
    Anonymous(InlineInstance, TypeId),
}

impl Publication {
    fn key(self) -> Key {
        match self {
            Self::Definition(definition) => Key::Definition(definition),
            Self::Associated { instance, .. } => Key::Associated(instance),
            Self::Inline(source) => Key::Inline(source),
            Self::Anonymous(instance, result) => Key::Anonymous(instance, result),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct ByteDuty {
    pub place: BytePlace,
    pub length: u64,
}

type Seal = (DefId, (Constant, TypeId), Vec<ByteDuty>);

#[derive(Default)]
pub(super) struct Pending {
    // The vectors retain discovery order so that failure selection is deterministic.
    duties: HashMap<DefId, Vec<ByteDuty>>,
    checked_keys: HashSet<(DefId, ByteDuty)>,
    completed: HashMap<Key, (Constant, TypeId)>,
    ready: VecDeque<DefId>,
    order: Vec<Publication>,
    retained: usize,
}
impl Pending {
    pub(super) const fn retained_slots(&self) -> usize {
        self.retained
    }
    fn queue(&mut self, owner: DefId) -> Result<(), Failure> {
        self.ready
            .try_reserve(1)
            .map_err(|_| "cyclic reference queue allocation failed")?;
        self.ready.push_back(owner);
        Ok(())
    }
}

impl Machine<'_, '_> {
    pub(in crate::const_eval) fn defer_cycle_contents(
        &mut self,
        owner: DefId,
        duty: ByteDuty,
    ) -> Result<(), Failure> {
        self.charge(1)?;
        if self
            .memory
            .cyclic
            .as_ref()
            .is_some_and(|pending| pending.checked_keys.contains(&(owner, duty)))
        {
            return Ok(());
        }
        // One vector entry and a conservatively charged pair of sparse-table entries.
        let slots = 32 + 4 * size_of::<(DefId, ByteDuty)>().div_ceil(size_of::<Constant>());
        self.reserve_cells(slots)?;
        let pending = self
            .memory
            .cyclic
            .get_or_insert_with(|| Box::new(Pending::default()));
        pending
            .checked_keys
            .try_reserve(1)
            .map_err(|_| "cyclic reference identity allocation failed")?;
        pending
            .duties
            .try_reserve(1)
            .map_err(|_| "cyclic reference owner allocation failed")?;
        if pending.completed.contains_key(&Key::Definition(owner))
            && !pending.duties.contains_key(&owner)
        {
            pending.queue(owner)?;
        }
        let duties = pending.duties.entry(owner).or_default();
        duties
            .try_reserve(1)
            .map_err(|_| "cyclic reference duty allocation failed")?;
        duties.push(duty);
        pending.checked_keys.insert((owner, duty));
        pending.retained = pending.retained.saturating_add(slots);
        Ok(())
    }

    pub(super) fn resolved_definition(&self, definition: DefId) -> Option<Constant> {
        self.completed_cycle_value(Key::Definition(definition))
            .or_else(|| Reader::new(self.evaluator.facts()).definition(definition))
    }

    pub(super) fn resolved_associated(&self, instance: Instance) -> Option<Constant> {
        self.completed_cycle_value(Key::Associated(instance))
            .or_else(|| Reader::new(self.evaluator.facts()).associated(instance))
    }

    pub(super) fn resolved_inline(&self, source: BodyOrigin) -> Option<Constant> {
        self.completed_cycle_value(Key::Inline(source))
            .or_else(|| Reader::new(self.evaluator.facts()).inline(source))
    }

    pub(super) fn resolved_anonymous(
        &self,
        instance: InlineInstance,
        ty: TypeId,
    ) -> Option<Constant> {
        self.completed_cycle_value(Key::Anonymous(instance, ty))
            .or_else(|| Reader::new(self.evaluator.facts()).inline_instance(instance, ty))
    }

    fn completed_cycle_value(&self, key: Key) -> Option<Constant> {
        self.memory
            .cyclic
            .as_ref()?
            .completed
            .get(&key)
            .map(|(value, _)| *value)
    }

    pub(super) fn publish_initializer(
        &mut self,
        publication: Publication,
        result: Constant,
        ty: TypeId,
    ) -> Result<(), Failure> {
        if self.memory.cyclic.is_none() {
            return self.commit_initializer(publication, result);
        }
        // A completed peer may be read by the current interpreter, but must
        // not reach the global value cache while an address it used is unpaid.
        self.charge(1)?;
        let slots = 16
            + 4 * size_of::<(Key, Constant, TypeId, Publication)>().div_ceil(size_of::<Constant>());
        self.reserve_cells(slots)?;
        let pending = self
            .memory
            .cyclic
            .as_mut()
            .ok_or("cyclic reference transaction disappeared")?;
        pending
            .completed
            .try_reserve(1)
            .map_err(|_| "cyclic initializer value allocation failed")?;
        pending
            .order
            .try_reserve(1)
            .map_err(|_| "cyclic initializer order allocation failed")?;
        if pending
            .completed
            .insert(publication.key(), (result, ty))
            .is_some()
        {
            return Err("cyclic initializer completed twice".into());
        }
        pending.order.push(publication);
        pending.retained = pending.retained.saturating_add(slots);
        if let Publication::Definition(definition) = publication
            && pending.duties.contains_key(&definition)
        {
            pending.queue(definition)?;
        }
        self.finish_ready_cycles()
    }

    pub(in crate::const_eval) fn cycle_static_pending(&self, owner: DefId) -> bool {
        self.active_initializers.contains(&owner)
            || self.completed_cycle_value(Key::Definition(owner)).is_some()
    }

    fn finish_ready_cycles(&mut self) -> Result<(), Failure> {
        while let Some((owner, (value, ty), duties)) = self.take_cycle_duties()? {
            self.validate_cycle_contents(owner, ty, value, &duties)?;
        }
        if self
            .memory
            .cyclic
            .as_ref()
            .is_some_and(|p| p.duties.is_empty())
        {
            self.commit_cycle_initializers()?;
        }
        Ok(())
    }

    fn take_cycle_duties(&mut self) -> Result<Option<Seal>, Failure> {
        let pending = self
            .memory
            .cyclic
            .as_mut()
            .ok_or("cyclic reference queue disappeared")?;
        let Some(owner) = pending.ready.pop_front() else {
            return Ok(None);
        };
        let value = *pending
            .completed
            .get(&Key::Definition(owner))
            .ok_or("cyclic reference requires the completed initializer")?;
        let duties = pending
            .duties
            .remove(&owner)
            .ok_or("cyclic reference queue lost its owner")?;
        Ok(Some((owner, value, duties)))
    }

    fn commit_cycle_initializers(&mut self) -> Result<(), Failure> {
        let Some(pending) = self.memory.cyclic.take() else {
            return Ok(());
        };
        self.charge(pending.order.len())?;
        for publication in pending.order {
            let (result, _) = *pending
                .completed
                .get(&publication.key())
                .ok_or("cyclic initializer lost its staged value")?;
            self.commit_initializer(publication, result)?;
        }
        Ok(())
    }

    fn commit_initializer(
        &mut self,
        publication: Publication,
        value: Constant,
    ) -> Result<(), Failure> {
        match publication {
            Publication::Definition(definition) => {
                self.evaluator.complete_definition(definition, value);
            }
            Publication::Associated {
                instance,
                source: true,
                ..
            } => {
                self.evaluator.complete_source_associated(instance, value)?;
            }
            Publication::Associated {
                instance,
                result,
                source: false,
            } => {
                self.evaluator
                    .complete_associated(instance, result, value)?;
            }
            Publication::Inline(source) => self.evaluator.complete_inline(source, value)?,
            Publication::Anonymous(instance, result) => {
                self.evaluator
                    .complete_inline_instance(instance, result, value)?;
            }
        }
        Ok(())
    }
}
