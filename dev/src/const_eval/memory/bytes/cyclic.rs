//! A backedge is proved against the owner's completed initialized bytes, not the declaration alone.
use super::{Backing, Constant, Failure, Machine, Reader, TypeId};
use crate::{const_eval::memory::BytePlace, resolve::model::DefId, sema::values::Origin};

impl Machine<'_, '_> {
    pub(in crate::const_eval) fn validate_cycle_contents(
        &mut self,
        owner: DefId,
        ty: TypeId,
        value: Constant,
        duties: &[BytePlace],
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
        duties: &[BytePlace],
        backing: &mut Backing,
    ) -> Result<(), Failure> {
        self.encode_bytes(backing, 0, ty, value)?;
        for &duty in duties {
            let location = Reader::new(self.evaluator.facts()).location(duty.root)?;
            if location.origin != Origin::Static(owner) || location.ty != ty {
                return Err("cyclic reference differs from its completed initializer".into());
            }
            self.validate_cycle_scalar(backing, duty)?;
        }
        Ok(())
    }

    fn validate_cycle_scalar(&mut self, backing: &Backing, duty: BytePlace) -> Result<(), Failure> {
        let size = self.footprint(duty.ty)?.size;
        let end = duty
            .offset
            .checked_add(size)
            .ok_or("cyclic reference span overflow")?;
        let start = usize::try_from(duty.offset)
            .map_err(|_| "cyclic reference offset exceeds host size")?;
        let end_index =
            usize::try_from(end).map_err(|_| "cyclic reference extent exceeds host size")?;
        let bytes = backing
            .bytes
            .get(start..end_index)
            .ok_or("cyclic reference exceeds its original allocation")?;
        self.charge(bytes.len().saturating_add(1))?;
        if let Some(tree) = &backing.fragments {
            let previous = tree
                .range(..duty.offset)
                .next_back()
                .is_some_and(|(_, fragment)| {
                    fragment.offset + u64::from(fragment.length) > duty.offset
                });
            let found = previous || tree.range(duty.offset..end).next().is_some();
            self.fragment_query_work(tree.len(), usize::from(found))?;
            if found {
                return Err("cyclic numeric reference uses symbolic pointer bytes".into());
            }
        }
        let initialized = (start..end_index).all(|index| backing.initialized(index));
        if !initialized {
            return Err(Failure::Fault("cyclic reference uses uninitialized bytes"));
        }
        Reader::new(self.evaluator.facts()).decode_primitive(duty.ty, bytes, &[u64::MAX])?;
        Ok(())
    }
}
