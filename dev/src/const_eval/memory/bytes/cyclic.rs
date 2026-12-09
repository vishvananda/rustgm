//! Validate initialized bytes, not declared shape alone, for content-dependent backedges.
use super::{Backing, Constant, Failure, Machine, Reader, TypeId};
use crate::{const_eval::cyclic_storage::ByteDuty, resolve::model::DefId, sema::values::Origin};

impl Machine<'_, '_> {
    pub(in crate::const_eval) fn validate_cycle_contents(
        &mut self,
        owner: DefId,
        ty: TypeId,
        value: Constant,
        duties: &[ByteDuty],
    ) -> Result<(), Failure> {
        let mut backing = self.empty_backing(ty)?;
        let previous = self.slots;
        self.slots = previous
            .checked_add(backing.retained_slots())
            .ok_or("cyclic initializer backing retention overflow")?;
        let result = self.validate_cycle_backing(owner, ty, value, duties, &mut backing);
        self.slots = previous;
        result
    }

    fn validate_cycle_backing(
        &mut self,
        owner: DefId,
        ty: TypeId,
        value: Constant,
        duties: &[ByteDuty],
        backing: &mut Backing,
    ) -> Result<(), Failure> {
        self.encode_bytes(backing, 0, ty, value)?;
        for &duty in duties {
            let location = Reader::new(self.evaluator.facts()).location(duty.place.root)?;
            if location.origin != Origin::Static(owner) || location.ty != ty {
                return Err("cyclic reference differs from its completed initializer".into());
            }
            self.validate_cycle_span(backing, duty)?;
        }
        Ok(())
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
