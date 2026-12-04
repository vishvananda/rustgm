//! Typed metadata and runtime alignment for projections through unsized tails.
use super::{Address, Lower};
use crate::{
    abi::{
        metadata::Metadata,
        tails::{Alignment, Offset},
    },
    body::ir::Place,
    lowir::{program::Value, vocabulary::Type},
    types::TypeId,
};

impl Lower<'_, '_, '_> {
    pub(super) fn metadata(&mut self, place: Place) -> Result<Value, &'static str> {
        // A selected reborrow can form a slice directly from array storage,
        // without an intermediate wide pointer or a metadata-bearing projection.
        if let Some(crate::types::Kind::Array { length, .. }) =
            self.context.types.kind(self.place_type(place)?)
        {
            return self.builder.integer(Type::I64, u128::from(length));
        }
        let Place::Projection(id) = place else {
            return Err("unsized place lacks projection metadata");
        };
        self.place_metadata
            .get(id)
            .copied()
            .ok_or("place metadata does not dominate its use")
    }
    pub(super) fn load_metadata(
        &mut self,
        base: Address,
        ty: TypeId,
    ) -> Result<Option<Value>, &'static str> {
        let ty = match self.context.layouts.pointer_metadata(
            self.context.types,
            self.context.aggregates,
            ty,
        )? {
            Metadata::Thin => return Ok(None),
            Metadata::Length => Type::I64,
            Metadata::VTable(_) => Type::Ptr,
            Metadata::Unknown(_) => return Err("referent has unresolved metadata"),
        };
        let tail = self.offset(base, 8)?;
        self.builder.load(ty, tail.operand).map(Some)
    }
    pub(super) fn field_address(
        &mut self,
        base: Address,
        offset: Offset,
        metadata: Option<Value>,
    ) -> Result<Address, &'static str> {
        base.field(&mut self.builder, offset, metadata)
    }
    pub(super) fn vtable_layout_word(
        &mut self,
        table: Value,
        offset: u64,
    ) -> Result<Value, &'static str> {
        crate::lower::address::vtable_layout_word(&mut self.builder, table, offset)
    }
    pub(super) fn align_tail_offset(
        &mut self,
        prefix: u64,
        alignment: Alignment,
        object_align: Value,
    ) -> Result<Value, &'static str> {
        crate::lower::address::align_tail_offset(&mut self.builder, prefix, alignment, object_align)
    }
    pub(super) fn round_extent(
        &mut self,
        extent: Value,
        align: Value,
    ) -> Result<Value, &'static str> {
        crate::lower::address::round_extent(&mut self.builder, extent, align)
    }
    pub(super) fn clamp_alignment(
        &mut self,
        value: Value,
        alignment: Alignment,
    ) -> Result<Value, &'static str> {
        crate::lower::address::clamp_alignment(&mut self.builder, value, alignment)
    }
}
