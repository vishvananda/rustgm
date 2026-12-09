//! Checked unsized field selection forwards metadata without reading its contents.
use super::{Constant, Failure, Machine, RawAccess, Reader, Resolved, TypeId};
use crate::{
    sema::{
        members::Selection,
        values::{Metadata, ProjectionStorage, StoredShape, TailStorage},
    },
    types::{Kind, Primitive},
};

#[cfg(test)]
#[path = "../../../tests/invariants/dst_metadata.rs"]
mod tests;
impl Machine<'_, '_> {
    pub(in crate::const_eval) fn project_field<const ADDRESS: bool>(
        &mut self,
        place: Resolved,
        field: Selection,
        target: TypeId,
    ) -> Result<Resolved, Failure> {
        if let Some(projected) = self.raw_dst_field(place, field, target)? {
            return Ok(projected);
        }
        Ok(Resolved {
            address: self.field_projection_for::<ADDRESS>(place, field, target)?,
            ty: target,
            raw: place.raw,
            union: None,
        })
    }
    #[cfg(test)]
    pub(super) fn field_projection(
        &mut self,
        place: Resolved,
        field: Selection,
        target: TypeId,
    ) -> Result<Constant, Failure> {
        self.field_projection_for::<false>(place, field, target)
    }
    pub(super) fn field_projection_for<const ADDRESS: bool>(
        &mut self,
        place: Resolved,
        field: Selection,
        target: TypeId,
    ) -> Result<Constant, Failure> {
        self.charge(1)?;
        let index = self.field_ordinal(field)?;
        if let Some(address) = self.enum_field_projection::<ADDRESS>(place, field, target)? {
            return Ok(address);
        }
        if self.byte_projecting(place)? {
            if !matches!(
                (self.evaluator.facts().types.kind(place.ty), field),
                (Some(Kind::Tuple(_)), Selection::Tuple(_))
                    | (Some(Kind::Adt(_, _)), Selection::Nominal(_))
            ) {
                return Err("constant byte field has a different projection capability".into());
            }
            self.prepare_field_layout(place.ty)?;
            let selected = Reader::new(self.evaluator.facts())
                .projection_layout(place.ty, u64::from(index))?;
            if selected.ty != target || !matches!(selected.storage, ProjectionStorage::Product) {
                return Err(
                    "constant byte field differs from its checked type or capability".into(),
                );
            }
            if let Selection::Nominal(field) = field {
                let members = &self.evaluator.facts().members;
                let variant = members
                    .variant(field)
                    .ok_or("constant byte field lacks owner")?;
                let group = members
                    .variants
                    .get(variant.0 as usize)
                    .ok_or("constant byte field lacks group")?;
                if !matches!(self.evaluator.facts().types.kind(place.ty),Some(Kind::Adt(owner,_)) if owner == group.owner)
                    || group.start.checked_add(index) != Some(field.0)
                    || field.0 >= group.end
                {
                    return Err("constant byte field has a different owner or ordinal".into());
                }
            }
            return self.byte_address(place, selected.offset, target);
        }
        self.project_raw_type(place)?;
        let metadata = Reader::new(self.evaluator.facts()).projected_metadata(
            place.ty,
            field,
            target,
            place.address.metadata(),
        )?;
        let stored = if let Some(metadata) = metadata {
            let reader = Reader::new(self.evaluator.facts());
            let actual = reader
                .location(
                    place
                        .address
                        .location()
                        .ok_or("tail projection lacks storage")?,
                )?
                .ty;
            match reader.tail_storage(place.ty, actual, u64::from(index), target, metadata)? {
                TailStorage::Field(stored) => stored,
                TailStorage::Backing(stored) => {
                    if stored != actual {
                        return Err("constant literal tail changed its backing identity".into());
                    }
                    return place.address.with_metadata(metadata);
                }
            }
        } else {
            target
        };
        let value = self
            .evaluator
            .projection(place.address, u64::from(index), stored)?;
        metadata.map_or(Ok(value), |metadata| value.with_metadata(metadata))
    }
    /// Retain whole raw DST references through their actual sized backing.
    pub(in crate::const_eval) fn raw_product_reference(
        &mut self,
        original: Resolved,
        metadata: Metadata,
        mutable: bool,
    ) -> Result<Option<Constant>, Failure> {
        let raw = original
            .raw
            .ok_or("constant raw product lacks its access anchor")?;
        if raw.ty != original.ty
            || raw.location != original.address.location()
            || original.union.is_some()
        {
            return Err("constant raw product differs from its checked anchor".into());
        }
        self.path(original.address)?.fields_only()?;
        let (base, physical) = self.raw_dst_backing(original)?;
        self.check_raw_product_extent(original, base, mutable)?;
        if !self.validate_raw_product(original.ty, base, physical, metadata)? {
            return Ok(None);
        }
        Ok(Some(if mutable {
            original.address
        } else {
            self.evaluator
                .share_reference(original.address, original.ty)?
        }))
    }

    fn check_raw_product_extent(
        &mut self,
        original: Resolved,
        base: Constant,
        mutable: bool,
    ) -> Result<(), Failure> {
        use crate::sema::values::WordTarget;
        let (pointer, _) = self.evaluator.pointer_words(base)?;
        let WordTarget::Value(pointer) = pointer else {
            return Err("constant raw product lacks physical pointer provenance".into());
        };
        let (address, steps) = self
            .evaluator
            .word_address(pointer, self.limits.steps.saturating_sub(self.work.steps))?;
        self.charge(steps)?;
        let root_ty = Reader::new(self.evaluator.facts())
            .location(address.root())?
            .ty;
        let root = self.footprint(root_ty)?;
        let align = self.pointed_extent(original.ty, original.address, false)?;
        let bytes = self.pointed_extent(original.ty, original.address, true)?;
        let end = address
            .offset()
            .checked_add(bytes)
            .filter(|&end| end <= root.size)
            .ok_or("constant raw product exceeds its original allocation")?;
        if u64::from(root.align) < align || !address.offset().is_multiple_of(align) {
            return Err("constant raw product reference is unaligned".into());
        }
        if mutable {
            self.check_raw_write_authority(
                original.address,
                address.root(),
                &(address.offset()..end),
            )?;
        }
        Ok(())
    }

    fn validate_raw_product(
        &mut self,
        mut logical: TypeId,
        mut base: Constant,
        mut physical: TypeId,
        metadata: Metadata,
    ) -> Result<bool, Failure> {
        use crate::const_eval::static_reads::ReadPurpose;
        loop {
            self.charge(1)?;
            let Some(tail_index) = self.product_tail_index(logical, physical)? else {
                return self.validate_raw_product_tail(base, logical, metadata);
            };
            for index in 0..tail_index {
                let selected = Reader::new(self.evaluator.facts())
                    .projection_layout(physical, u64::from(index))?;
                self.raw_dst_field_type(logical, physical, index, selected.ty, metadata)?;
                let address = self
                    .evaluator
                    .projection(base, u64::from(index), selected.ty)?;
                if self
                    .read_for(
                        Resolved {
                            address,
                            ty: selected.ty,
                            raw: None,
                            union: None,
                        },
                        ReadPurpose::ReferenceValidation,
                    )?
                    .is_none()
                {
                    return Ok(false);
                }
            }
            let (tail, work) = self.evaluator.value_tail_extent(logical)?;
            self.charge(work)?;
            let next = tail
                .tail()
                .ok_or("constant raw product has no original tail")?;
            let stored = self.raw_dst_field_type(logical, physical, tail_index, next, metadata)?;
            base = self
                .evaluator
                .projection(base, u64::from(tail_index), stored)?;
            logical = next;
            physical = stored;
        }
    }
    fn validate_raw_product_tail(
        &mut self,
        base: Constant,
        ty: TypeId,
        metadata: Metadata,
    ) -> Result<bool, Failure> {
        let address = base.with_metadata(metadata)?;
        let place = Resolved {
            address,
            ty,
            raw: Some(RawAccess {
                location: address.location(),
                ty,
                alignment: super::RawAlignment::Required,
            }),
            union: None,
        };
        match metadata {
            Metadata::Length(_) => self.checked_sequence_reference(place, false, None),
            Metadata::Object { .. } => self.checked_object_reference(place, false),
        }
        .map(|selected| selected.is_some())
    }

    fn product_tail_index(
        &mut self,
        logical: TypeId,
        physical: TypeId,
    ) -> Result<Option<u32>, Failure> {
        if matches!(
            self.evaluator.facts().types.kind(logical),
            Some(Kind::Slice(_) | Kind::Primitive(Primitive::Str) | Kind::Dynamic { .. })
        ) {
            return Ok(None);
        }
        self.prepare_field_layout(physical)?;
        let StoredShape::Product {
            fields,
            union: false,
            ..
        } = Reader::new(self.evaluator.facts()).storage_shape(physical)?
        else {
            return Err("constant raw product has no initialized storage fields".into());
        };
        let index = fields
            .len()
            .checked_sub(1)
            .ok_or("constant raw product has no tail")?;
        u32::try_from(index)
            .map(Some)
            .map_err(|_| "constant raw product has too many fields".into())
    }

    fn field_ordinal(&self, field: Selection) -> Result<u32, Failure> {
        Ok(match field {
            Selection::Tuple(index) => index,
            Selection::Nominal(field) => self
                .evaluator
                .facts()
                .members
                .ordinal(field)
                .ok_or("missing constant field ordinal")?,
        })
    }
    fn prepare_field_layout(&mut self, ty: TypeId) -> Result<(), Failure> {
        if self.evaluator.facts().layouts.get(ty).is_none() {
            let (_, work) = self
                .evaluator
                .address_layout(ty, self.limits.steps.saturating_sub(self.work.steps))?;
            self.charge(work)?;
        }
        Ok(())
    }
    /// Project through a raw, length-bearing product only when the logical
    /// field and the original sized storage agree. Keep the physical raw
    /// anchor for the eventual read, write or reborrow.
    fn raw_dst_field(
        &mut self,
        place: Resolved,
        field: Selection,
        target: TypeId,
    ) -> Result<Option<Resolved>, Failure> {
        let (Some(mut raw), Some(metadata @ Metadata::Length(_))) =
            (place.raw, place.address.metadata())
        else {
            return Ok(None);
        };
        if self.evaluator.facts().types.is_sized(place.ty) != Some(false) {
            return Ok(None);
        }
        let index = self.field_ordinal(field)?;
        let forwarded = Reader::new(self.evaluator.facts()).projected_metadata(
            place.ty,
            field,
            target,
            Some(metadata),
        )?;
        self.path(place.address)?.fields_only()?;
        let (base, physical) = self.raw_dst_backing(place)?;
        let stored = self.raw_dst_field_type(place.ty, physical, index, target, metadata)?;
        if self.evaluator.facts().types.is_sized(raw.ty) == Some(false) {
            raw.ty = physical;
            raw.location = base.location();
        }
        let address = self.evaluator.projection(base, u64::from(index), stored)?;
        let address = forwarded.map_or(Ok(address), |metadata| address.with_metadata(metadata))?;
        Ok(Some(Resolved {
            address,
            ty: target,
            raw: Some(raw),
            union: None,
        }))
    }
    fn raw_dst_backing(&mut self, place: Resolved) -> Result<(Constant, TypeId), Failure> {
        let ty = Reader::new(self.evaluator.facts())
            .location(
                place
                    .address
                    .location()
                    .ok_or("constant raw product lacks backing storage")?,
            )?
            .ty;
        self.prepare_field_layout(ty)?;
        let Some(Kind::Adt(owner, _)) = self.evaluator.facts().types.kind(ty) else {
            return Ok((place.address, ty));
        };
        if self.evaluator.unsafe_cell_item()? != Some(owner)
            || matches!(self.evaluator.facts().types.kind(place.ty), Some(Kind::Adt(item, _)) if item == owner)
        {
            return Ok((place.address, ty));
        }
        // UnsafeCell::get keeps the original address. Follow its actual
        // zero-offset field without manufacturing a new write permission.
        let reader = Reader::new(self.evaluator.facts());
        let StoredShape::Product {
            fields: &[inner],
            union: false,
            ..
        } = reader.storage_shape(ty)?
        else {
            return Err("constant raw cell product requires its actual backing field".into());
        };
        if reader.projection_layout(ty, 0)?.offset != 0 {
            return Err("constant raw cell product changed its backing offset".into());
        }
        self.prepare_field_layout(inner)?;
        Ok((self.evaluator.projection(place.address, 0, inner)?, inner))
    }
    fn raw_dst_field_type(
        &mut self,
        logical: TypeId,
        physical: TypeId,
        index: u32,
        target: TypeId,
        metadata: Metadata,
    ) -> Result<TypeId, Failure> {
        let (parent_align, field) = match metadata {
            Metadata::Length(_) => {
                let (extent, work) = self.evaluator.fixed_storage_tail(logical)?;
                self.charge(work)?;
                (
                    extent
                        .ok_or("constant raw product lost its fixed tail")?
                        .align,
                    Reader::new(self.evaluator.facts()).fixed_unsized_field(logical, index)?,
                )
            }
            Metadata::Object { concrete, .. } => {
                let concrete_align = self.footprint(concrete)?.align;
                let (extent, work) = self.evaluator.value_tail_extent(logical)?;
                self.charge(work)?;
                let (field, work) =
                    self.evaluator
                        .value_tail_offset(logical, index, concrete_align)?;
                self.charge(work)?;
                (extent.alignment(Some(concrete_align))?, Some(field))
            }
        };
        let facts = self.evaluator.facts();
        let reader = Reader::new(facts);
        let layout = facts
            .layouts
            .get(physical)
            .ok_or("missing raw product backing layout")?;
        let selected = reader.projection_layout(physical, u64::from(index))?;
        if parent_align != layout.align
            || field != Some((target, selected.offset))
            || !matches!(selected.storage, ProjectionStorage::Product)
            || !matches!(reader.tail_storage(logical, physical, u64::from(index), target, metadata)?, TailStorage::Field(stored) if stored == selected.ty)
        {
            return Err("constant raw product field differs from its physical backing".into());
        }
        Ok(selected.ty)
    }
    fn enum_field_projection<const ADDRESS: bool>(
        &mut self,
        place: Resolved,
        field: Selection,
        target: TypeId,
    ) -> Result<Option<Constant>, Failure> {
        use crate::types::{
            Kind,
            aggregate::{Kind as AggregateKind, Representation},
        };
        let (Selection::Nominal(field), Some(Kind::Adt(owner, _))) =
            (field, self.evaluator.facts().types.kind(place.ty))
        else {
            return Ok(None);
        };
        let Some(definition) = self
            .evaluator
            .facts()
            .aggregates
            .get(owner)
            .filter(|definition| definition.kind == AggregateKind::Enum)
        else {
            return Ok(None);
        };
        let explicit =
            definition.repr.tag.is_some() || definition.repr.representation == Representation::C;
        let ordinary =
            definition.repr.tag.is_none() && definition.repr.representation == Representation::Rust;
        let tagless = definition.repr.tag.is_none()
            && definition.repr.representation == Representation::Rust
            && self.evaluator.facts().members.variants(owner).len() == 1;
        let nullable = self
            .evaluator
            .facts()
            .aggregates
            .nullable_enum(owner)
            .is_some();
        if !explicit && !ordinary && !nullable {
            return Ok(None);
        }
        self.footprint(place.ty)?;
        let shape = self
            .evaluator
            .facts()
            .layouts
            .get(place.ty)
            .ok_or("missing prepared enum field layout")?
            .shape;
        let tagged = matches!(
            shape,
            crate::abi::layout::Shape::Aggregate { tag: Some(_), .. }
        );
        let niche = matches!(shape, crate::abi::layout::Shape::Niche { .. });
        if !tagged && !tagless && !niche {
            return Ok(None);
        }
        let selected = Reader::new(self.evaluator.facts()).enum_field_layout(place.ty, field)?;
        if selected.ty != target {
            return Err(if tagged {
                "constant enum field differs from its checked type"
            } else {
                "constant tagless enum field differs from its checked type"
            }
            .into());
        }
        if tagged && ordinary && !explicit && !self.physical_default_field::<ADDRESS>(place)? {
            return Ok(None);
        }
        if tagged || niche {
            self.byte_address(place, selected.offset, target).map(Some)
        } else {
            Ok(None)
        }
    }
    fn physical_default_field<const ADDRESS: bool>(
        &mut self,
        place: Resolved,
    ) -> Result<bool, Failure> {
        let physical = ADDRESS || place.raw.is_some() || self.byte_projecting(place)?;
        let images = Reader::new(self.evaluator.facts()).has_image_storage();
        if !physical && !self.has_byte_roots() && !images {
            return Ok(false);
        }
        let path = self.path(place.address)?;
        let root = path.root;
        if self.byte_root(root).is_some() || images && self.path_has_image(root, &path.fields)? {
            return Ok(true);
        }
        let reader = Reader::new(self.evaluator.facts());
        let stored = reader.location(root)?;
        let persistent = matches!(stored.origin, crate::sema::values::Origin::Static(_));
        if !physical && !persistent {
            return Ok(false);
        }
        self.byte_family(stored.ty)
    }
}
