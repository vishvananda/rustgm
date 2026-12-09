//! Validate initialized bytes, not declared shape alone, for content-dependent backedges.
use super::{Backing, Constant, Failure, Machine, Read, Reader, TypeId, continuations::Source};
use crate::{
    const_eval::{
        cyclic_storage::{ByteDuty, WordDuty},
        static_reads::ReadPurpose,
    },
    resolve::model::DefId,
    sema::values::{Origin, StoredShape},
};

impl Machine<'_, '_> {
    pub(in crate::const_eval::memory) fn cyclic_content_target(
        &mut self,
        ty: TypeId,
    ) -> Result<bool, Failure> {
        if self.cyclic_scalar_target(ty) {
            return Ok(true);
        }
        if !self.byte_family(ty)? {
            return Ok(false);
        }
        let facts = self.evaluator.facts();
        Ok(matches!(
            Reader::new(facts).storage_shape(ty)?,
            StoredShape::Array { .. }
                | StoredShape::Product { union: false, .. }
                | StoredShape::Enumeration { .. }
                | StoredShape::Niche
        ))
    }

    pub(in crate::const_eval) fn validate_cycle_contents(
        &mut self,
        owner: DefId,
        ty: TypeId,
        value: Constant,
        duties: &[ByteDuty],
    ) -> Result<(), Failure> {
        let backing = self.empty_backing(ty)?;
        let previous = self.slots;
        self.slots = previous
            .checked_add(backing.retained_slots())
            .ok_or("cyclic initializer backing retention overflow")?;
        let result = self.validate_cycle_backing(owner, ty, value, duties, backing);
        self.slots = previous;
        result
    }

    fn validate_cycle_backing(
        &mut self,
        owner: DefId,
        ty: TypeId,
        value: Constant,
        duties: &[ByteDuty],
        mut backing: Backing,
    ) -> Result<(), Failure> {
        self.encode_bytes(&mut backing, 0, ty, value)?;
        let mut aggregate = false;
        for &duty in duties {
            let location = Reader::new(self.evaluator.facts()).location(duty.place.root)?;
            if location.origin != Origin::Static(owner) || location.ty != ty {
                return Err("cyclic reference differs from its completed initializer".into());
            }
            if self.cyclic_scalar_target(duty.place.ty) {
                self.validate_cycle_span(&backing, duty)?;
            } else {
                aggregate = true;
            }
        }
        if aggregate {
            self.with_scratch_backing(backing, |machine, id| {
                for &duty in duties {
                    machine.charge(1)?;
                    if !machine.cyclic_scalar_target(duty.place.ty) {
                        machine.validate_cycle_aggregate(Source::Backing(id), duty)?;
                    }
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    fn validate_cycle_aggregate(&mut self, source: Source, duty: ByteDuty) -> Result<(), Failure> {
        let ty = duty.place.ty;
        let width = self.footprint(ty)?.size;
        let count = if width == 0 {
            duty.length.min(1)
        } else {
            duty.length
        };
        for index in 0..count {
            self.charge(1)?;
            let offset = index
                .checked_mul(width)
                .and_then(|delta| duty.place.offset.checked_add(delta))
                .ok_or("cyclic aggregate extent overflow")?;
            // A reborrow normally checks the selected view, not every reachable
            // referent. Here we own publication, so collect every symbolic duty
            // and disallow opaque value reads that could conceal pointer words.
            let (_, duties) =
                self.decode_byte_storage(source, offset, ty, ReadPurpose::Value, true)?;
            let slots = duties
                .capacity()
                .saturating_mul(size_of::<super::continuations::Duty>())
                .div_ceil(size_of::<Constant>());
            let previous = self.slots;
            self.reserve_cells(slots)?;
            self.slots += slots;
            let checked = self.retain_cycle_words(&duties);
            self.slots = previous;
            checked?;
        }
        Ok(())
    }

    fn retain_cycle_words(&mut self, duties: &[super::continuations::Duty]) -> Result<(), Failure> {
        for duty in duties {
            self.defer_cycle_word(WordDuty {
                address: duty.address,
                ty: duty.ty,
                mutable: duty.mutable,
                may_dangle: duty.may_dangle,
            })?;
        }
        Ok(())
    }

    pub(in crate::const_eval) fn check_cycle_word(
        &mut self,
        duty: WordDuty,
    ) -> Result<bool, Failure> {
        self.charge(1)?;
        if duty.may_dangle {
            self.reference_bits(duty.address, duty.ty)?;
            return Ok(true);
        }
        let Read::Value(checked) =
            self.validate_word_reference(duty.address, duty.ty, duty.mutable)?
        else {
            return Ok(false);
        };
        if checked != duty.address {
            return Err("cyclic reference validation changed a symbolic word".into());
        }
        Ok(true)
    }

    fn validate_cycle_span(&mut self, backing: &Backing, duty: ByteDuty) -> Result<(), Failure> {
        let target = duty.place.ty;
        let width = self.footprint(target)?.size;
        let offset = duty.place.offset;
        let end = width
            .checked_mul(duty.length)
            .and_then(|span| offset.checked_add(span))
            .ok_or("cyclic reference span overflow")?;
        let start =
            usize::try_from(offset).map_err(|_| "cyclic reference offset exceeds host size")?;
        let end_index =
            usize::try_from(end).map_err(|_| "cyclic reference extent exceeds host size")?;
        let bytes = backing
            .bytes
            .get(start..end_index)
            .ok_or("cyclic reference exceeds its original allocation")?;
        self.charge(bytes.len().saturating_add(1))?;
        if let Some(tree) = &backing.fragments {
            let previous = tree
                .range(..offset)
                .next_back()
                .is_some_and(|(_, fragment)| fragment.offset + u64::from(fragment.length) > offset);
            let found = previous || tree.range(offset..end).next().is_some();
            self.fragment_query_work(tree.len(), usize::from(found))?;
            if found {
                return Err("cyclic numeric reference uses symbolic pointer bytes".into());
            }
        }
        if !(start..end_index).all(|index| backing.initialized(index)) {
            return Err(Failure::Fault("cyclic reference uses uninitialized bytes"));
        }
        if !self.all_numeric_bits_valid(target) {
            let width = usize::try_from(width)
                .ok()
                .filter(|&width| width != 0)
                .ok_or("cyclic reference requires a sized scalar element")?;
            let reader = Reader::new(self.evaluator.facts());
            for element in bytes.chunks_exact(width) {
                reader.decode_primitive(target, element, &[u64::MAX])?;
            }
        }
        Ok(())
    }
}
