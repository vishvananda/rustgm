//! Address-only queries expose checked target extents to the constant interpreter.
use super::{Evaluator, Failure, TypeId};
use crate::abi::{
    layout::padded,
    metadata::Metadata,
    tails::{Alignment, Extent, Offset},
};

pub(crate) enum PointerLayout {
    Thin,
    Length,
    VTable(TypeId),
}

#[derive(Clone, Copy)]
pub(crate) struct TailExtent(Extent);

impl TailExtent {
    pub(crate) fn tail(self) -> Option<TypeId> {
        self.0.tail.map(|(tail, _)| tail)
    }

    pub(crate) fn alignment(self, object: Option<u32>) -> Result<u32, &'static str> {
        alignment_for(self.0.alignment, object)
    }

    pub(crate) fn bounded_size(bytes: u64) -> Result<u64, &'static str> {
        padded(bytes, 1)
    }

    pub(crate) fn extend(self, bytes: u64, object: Option<u32>) -> Result<u64, &'static str> {
        let prefix = match self.0.tail.ok_or("constant extent lost its tail")?.1 {
            Offset::Fixed(bytes) => bytes,
            Offset::Aligned { prefix, alignment } => {
                padded(prefix, alignment_for(alignment, object)?)?
            }
        };
        padded(
            prefix
                .checked_add(bytes)
                .ok_or("constant pointed extent overflows usize")?,
            self.alignment(object)?,
        )
    }
}

fn alignment_for(alignment: Alignment, object: Option<u32>) -> Result<u32, &'static str> {
    if alignment.is_dynamic() {
        let object = object.ok_or("dynamic pointed extent lacks actual vtable alignment")?;
        Ok(object.clamp(alignment.minimum, alignment.maximum))
    } else {
        Ok(alignment.minimum)
    }
}

impl Evaluator<'_> {
    pub(crate) fn value_layout_metadata(
        &mut self,
        ty: TypeId,
    ) -> Result<(PointerLayout, usize), Failure> {
        let facts = &mut *self.queries.typing.facts;
        let before = facts.layouts.metadata_steps();
        let plan = match facts
            .layouts
            .pointer_metadata(&facts.types, &facts.aggregates, ty)?
        {
            Metadata::Thin => PointerLayout::Thin,
            Metadata::Length => PointerLayout::Length,
            Metadata::VTable(target) => PointerLayout::VTable(target),
            Metadata::Unknown(_) => {
                return Err("source value layout retains an unresolved tail".into());
            }
        };
        let work = facts
            .layouts
            .metadata_steps()
            .saturating_sub(before)
            .saturating_add(1);
        Ok((plan, work))
    }

    pub(crate) fn value_tail_offset(
        &mut self,
        ty: TypeId,
        index: u32,
        object_align: u32,
    ) -> Result<((TypeId, u64), usize), Failure> {
        let facts = &mut *self.queries.typing.facts;
        let before = facts
            .layouts
            .tail_steps()
            .saturating_add(facts.layouts.steps);
        let (field, offset) = facts
            .layouts
            .unsized_field(&facts.types, &facts.aggregates, ty, index)
            .map_err(|error| Failure::Invalid(error.message))?;
        let bytes = match offset {
            Offset::Fixed(bytes) => bytes,
            Offset::Aligned { prefix, alignment } => {
                padded(prefix, alignment_for(alignment, Some(object_align))?)?
            }
        };
        let steps = facts
            .layouts
            .tail_steps()
            .saturating_add(facts.layouts.steps);
        Ok((
            (field, bytes),
            steps.saturating_sub(before).saturating_add(1),
        ))
    }

    pub(crate) fn value_tail_extent(&mut self, ty: TypeId) -> Result<(TailExtent, usize), Failure> {
        let facts = &mut *self.queries.typing.facts;
        let before = facts
            .layouts
            .tail_steps()
            .saturating_add(facts.layouts.steps);
        let extent = facts
            .layouts
            .unsized_extent(&facts.types, &facts.aggregates, ty)?;
        let steps = facts
            .layouts
            .tail_steps()
            .saturating_add(facts.layouts.steps);
        Ok((
            TailExtent(extent),
            steps.saturating_sub(before).saturating_add(1),
        ))
    }
}
