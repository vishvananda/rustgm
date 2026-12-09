//! Raw reads validate existing symbolic storage without inventing byte reinterpretation.
#[cfg(test)]
#[path = "../../tests/invariants/mutable_refs.rs"]
mod mutable_tests;
#[cfg(test)]
#[path = "../../tests/invariants/reconstructed_refs.rs"]
mod reference_tests;
#[cfg(test)]
#[path = "../../tests/invariants/raw_access.rs"]
mod tests;
use super::{
    Failure, Machine,
    memory::{RawAccess, RawAlignment, Resolved},
};
use crate::{
    resolve::model::DefId,
    sema::values::{Constant, LocationId, Origin, Reader, View, WritePermission},
    types::TypeId,
};
impl Machine<'_, '_> {
    pub(super) fn initialize_storage(
        &mut self,
        requirement: super::Requirement,
    ) -> Result<bool, Failure> {
        if let super::Requirement::InitializerBody(definition) = requirement
            && let Some(&target) = self.bodies.definitions.get(&definition)
        {
            self.push(target, &[], super::ReturnTo::Root)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub(super) fn check_static_read(&self, id: DefId) -> Result<(), Failure> {
        let facts = self.evaluator.facts();
        if facts
            .foreign
            .as_deref()
            .is_some_and(|r| r.imports_global(id))
            && facts
                .crates
                .as_deref()
                .is_none_or(|linkage| linkage.imported_storage(id).is_none())
        {
            return Err("constant execution cannot read external static contents".into());
        }
        if facts.mutable_static(id)
            && self.context != super::static_reads::EvaluationContext::Static
        {
            return Err("constant execution cannot read mutable static storage".into());
        }
        Ok(())
    }
    pub(super) fn project_raw_type(&mut self, place: Resolved) -> Result<(), Failure> {
        if place.raw.is_some() {
            self.path(place.address)?.fields_only()?;
            let location = place
                .address
                .location()
                .ok_or("constant pointer has no allocation provenance")?;
            if !Reader::new(self.evaluator.facts()).same_storage_type(
                Reader::new(self.evaluator.facts()).location(location)?.ty,
                place.ty,
            ) {
                return Err(
                    "raw pointer type reinterpretation in constant execution is not implemented"
                        .into(),
                );
            }
        }
        Ok(())
    }
    pub(super) fn footprint(
        &mut self,
        ty: TypeId,
    ) -> Result<crate::sema::values::StorageLayout, Failure> {
        let (layout, work) = self
            .evaluator
            .storage_layout(ty, self.limits.steps.saturating_sub(self.work.steps))?;
        self.charge(work)?;
        Ok(layout)
    }
    pub(super) fn storage_offset(
        &mut self,
        ty: TypeId,
        path: &[u64],
    ) -> Result<(TypeId, u64), Failure> {
        let (ty, offset, _) = self.storage_coordinates::<false>(ty, path)?;
        Ok((ty, offset))
    }
    pub(super) fn storage_coordinates<const IMAGE: bool>(
        &mut self,
        ty: TypeId,
        path: &[u64],
    ) -> Result<(TypeId, u64, Option<super::memory::ImagePath>), Failure> {
        self.storage_coordinates_for::<IMAGE>(ty, path, false)
    }
    pub(super) fn storage_coordinates_for<const IMAGE: bool>(
        &mut self,
        mut ty: TypeId,
        path: &[u64],
        product_only: bool,
    ) -> Result<(TypeId, u64, Option<super::memory::ImagePath>), Failure> {
        let mut offset = 0u64;
        let mut image = None;
        for (position, &index) in path.iter().enumerate() {
            self.charge(1)?;
            if product_only && !self.statically_initialized_product(ty) {
                return Err(
                    "constant static subobject requires an unconditional product field".into(),
                );
            }
            let field = Reader::new(self.evaluator.facts()).projection_layout(ty, index)?;
            match field.storage {
                crate::sema::values::ProjectionStorage::Product => {}
                crate::sema::values::ProjectionStorage::UnionField { .. } => {
                    if IMAGE && image.is_none() {
                        image = Some(super::memory::ImagePath {
                            owner: ty,
                            prefix: position,
                            offset,
                        });
                    }
                    if field.offset != 0 {
                        return Err("constant union projection has a nonzero offset".into());
                    }
                }
            }
            offset = offset
                .checked_add(field.offset)
                .ok_or("constant storage offset overflow")?;
            ty = field.ty;
        }
        Ok((ty, offset, image))
    }
    // These field and element paths exist in every initialized value of the
    // static's type. A union or enum path would need its actual stored state.
    pub(super) fn statically_initialized_product(&self, ty: TypeId) -> bool {
        use crate::types::{Kind, aggregate};
        let facts = self.evaluator.facts();
        match facts.types.kind(ty) {
            Some(Kind::Array { .. } | Kind::Tuple(_)) => true,
            Some(Kind::Adt(item, _)) => facts
                .aggregates
                .get(item)
                .is_some_and(|definition| definition.kind == aggregate::Kind::Struct),
            _ => false,
        }
    }
    pub(super) fn check_raw_read(
        &mut self,
        place: Resolved,
        access: RawAccess,
        root: LocationId,
        path: &[u64],
    ) -> Result<(), Failure> {
        self.check_raw_access(place, access, root, path, false)
    }
    pub(super) fn shared_raw_reference(
        &mut self,
        place: Resolved,
    ) -> Result<Option<crate::sema::values::Constant>, Failure> {
        self.raw_reference(place, false)
    }
    pub(super) fn mutable_raw_reference(
        &mut self,
        place: Resolved,
    ) -> Result<Option<crate::sema::values::Constant>, Failure> {
        self.raw_reference(place, true)
    }
    /// Validate a raw reborrow without treating a symbolic address as a value read.
    fn raw_reference(
        &mut self,
        place: Resolved,
        mutable: bool,
    ) -> Result<Option<crate::sema::values::Constant>, Failure> {
        if place.raw.is_none() {
            return Err("constant raw shared reference lacks its access anchor".into());
        }
        if let View::Address { bits } = Reader::new(self.evaluator.facts()).view(place.address)?
            && let Some(layout) = self.numeric_reborrow_extent(place)?
            && layout.size == 0
        {
            // No data bytes are accessible, so no allocation is needed.
            // Keep the original address and length without creating provenance.
            Self::check_numeric_reference_bits(bits, layout.align)?;
            return Ok(Some(place.address));
        }
        self.checked_reference(place, mutable)
    }
    fn numeric_reborrow_extent(
        &mut self,
        place: Resolved,
    ) -> Result<Option<crate::sema::values::StorageLayout>, Failure> {
        use crate::{
            sema::values::Metadata,
            types::{Kind, Primitive},
        };
        let types = &self.evaluator.facts().types;
        match place.address.metadata() {
            None if types.is_sized(place.ty) == Some(true) => self.footprint(place.ty).map(Some),
            Some(Metadata::Length(length))
                if matches!(
                    types.kind(place.ty),
                    Some(Kind::Slice(_) | Kind::Primitive(Primitive::Str))
                ) =>
            {
                let element = Reader::new(self.evaluator.facts()).sequence_element(place.ty)?;
                // The zero-length case never promises an element value.
                // For numeric, nonempty ZST storage this profile has a
                // direct inhabitant for unit, not for an arbitrary ZST.
                if length != 0 && element != TypeId::UNIT {
                    return Ok(None);
                }
                self.reference_extent(place.address, place.ty).map(Some)
            }
            _ => Ok(None),
        }
    }
    pub(super) fn union_reference(
        &mut self,
        place: Resolved,
        mutable: bool,
    ) -> Result<Option<crate::sema::values::Constant>, Failure> {
        let field = place
            .union
            .ok_or("constant union reference lacks a field capability")?;
        let (address, work) = self.evaluator.union_address(
            place.address,
            field.owner,
            field.field,
            self.limits.steps.saturating_sub(self.work.steps),
        )?;
        self.charge(work)?;
        self.checked_reference(
            Resolved {
                address,
                union: None,
                ..place
            },
            mutable,
        )
    }
    fn checked_reference(
        &mut self,
        place: Resolved,
        mutable: bool,
    ) -> Result<Option<crate::sema::values::Constant>, Failure> {
        let cstr = crate::sema::compiler_items::c_strings::storage_profile(
            self.evaluator.facts(),
            place.ty,
        )?;
        if cstr.is_some()
            || matches!(
                self.evaluator.facts().types.kind(place.ty),
                Some(
                    crate::types::Kind::Primitive(crate::types::Primitive::Str)
                        | crate::types::Kind::Slice(_)
                )
            )
        {
            return self.checked_sequence_reference(place, mutable, cstr);
        }
        if matches!(
            place.address.metadata(),
            Some(crate::sema::values::Metadata::Length(_))
        ) && let Some(crate::types::Kind::Adt(item, arguments)) =
            self.evaluator.facts().types.kind(place.ty)
            && self.evaluator.unsafe_cell_item()? == Some(item)
            && self
                .evaluator
                .facts()
                .types
                .arguments(arguments)
                .is_some_and(|mut args| {
                    args.next()
                        == Some(crate::types::arguments::Argument::Type(TypeId::primitive(
                            crate::types::Primitive::Str,
                        )))
                        && args.next().is_none()
                })
        {
            return self.str_cell_reference(place, mutable);
        }
        if let Some(selected) = self.byte_place(place)? {
            return self.checked_byte_reference(place, selected, mutable);
        }
        let (root, path) = self.path(place.address)?.fields_only()?;
        let location = Reader::new(self.evaluator.facts()).location(root)?;
        let address_only = self.static_reference_address_only(location.origin)?;
        let root_type = location.ty;
        let root_layout = self.footprint(root_type)?;
        let (ty, offset, union) =
            self.storage_coordinates_for::<true>(root_type, &path, address_only)?;
        if !Reader::new(self.evaluator.facts()).same_storage_type(ty, place.ty) {
            return Err(
                "raw pointer type reinterpretation in constant execution is not implemented".into(),
            );
        }
        let leaf = self.footprint(ty)?;
        if offset
            .checked_add(leaf.size)
            .is_none_or(|end| end > root_layout.size)
        {
            return Err("constant reference is outside allocation bounds".into());
        }
        // Forming a transient, typed local view does not write any bytes.
        // Keep the incoming restriction. Every actual store through the view
        // still checks it, and publication cannot keep the frame allocation.
        let transient = mutable
            && place.address.write_permission() == Some(WritePermission::SharedDerived)
            && place.raw.is_some()
            && union.is_none()
            && matches!(location.origin, Origin::Allocation)
            && self.memory.has_typed_frame_value(root);
        if mutable && !transient {
            self.check_reference_authority(
                place.address,
                root,
                location.origin,
                &(offset..offset + leaf.size),
            )?;
        }
        // A packed raw base may permit a by-value field read. Creating a
        // reference additionally requires the actual selected leaf's alignment.
        if root_layout.align < leaf.align || !offset.is_multiple_of(u64::from(leaf.align)) {
            return Err(if mutable {
                "constant raw mutable reference is unaligned"
            } else {
                "constant raw shared reference is unaligned"
            }
            .into());
        }
        if address_only {
            // An active or non-readable static has separately owned storage.
            // An address-only edge must still authenticate its raw base.
            if let Some(access) = place.raw {
                self.check_raw_anchor(access, root, root_type, root_layout, false, true)?;
            }
        } else if !self.reference_backing(place, mutable, root, &path, union)? {
            return Ok(None);
        }
        Ok(Some(if mutable {
            place.address
        } else {
            self.evaluator.share_reference(place.address, place.ty)?
        }))
    }
    fn check_reference_authority(
        &mut self,
        address: Constant,
        root: LocationId,
        origin: Origin,
        span: &std::ops::Range<u64>,
    ) -> Result<(), Failure> {
        let writable = address.write_permission() == Some(WritePermission::Writable);
        if let Origin::Static(id) = origin {
            if writable && self.evaluator.facts().mutable_static(id) {
                // Reborrowing an existing mutable static does not access its
                // contents. An actual CTFE read or store still rejects separately.
                return Ok(());
            }
            return Err("constant mutable raw reference lacks mutable static authority".into());
        }
        if !writable
            && address
                .shared_origin(Reader::new(self.evaluator.facts()))
                .is_none()
        {
            return Err(
                "constant mutable raw references from shared-derived pointers are not implemented"
                    .into(),
            );
        }
        self.check_raw_write_authority(address, root, span)
    }
    fn reference_backing(
        &mut self,
        place: Resolved,
        mutable: bool,
        root: LocationId,
        path: &[u64],
        union: Option<super::memory::ImagePath>,
    ) -> Result<bool, Failure> {
        use super::static_reads::ReadPurpose::ReferenceValidation;
        if mutable
            && let Some(union) = union
            && self.local_scalar_union_field(root, path, union)?
        {
            // A whole scalar field can be initialized or repaired through an
            // exclusive borrow. Check the raw base and backing Image without
            // decoding the old field. Reading through the borrow still decodes it.
            if let Some(access) = place.raw {
                self.check_raw_read(place, access, root, path)?;
            }
            return Ok(self
                .read_storage(
                    root,
                    &path[..union.prefix],
                    None,
                    union.owner,
                    ReferenceValidation,
                )?
                .is_some());
        }
        Ok(self.read_for(place, ReferenceValidation)?.is_some())
    }
    fn static_reference_address_only(
        &self,
        origin: crate::sema::values::Origin,
    ) -> Result<bool, Failure> {
        let crate::sema::values::Origin::Static(id) = origin else {
            return Ok(false);
        };
        if self.active_initializers.contains(&id) {
            return Ok(true);
        }
        if !self.evaluator.facts().mutable_static(id) && self.check_static_read(id).is_ok() {
            return Ok(false);
        }
        if self
            .evaluator
            .facts()
            .foreign
            .as_deref()
            .and_then(|registry| registry.global(id))
            .is_some_and(|global| global.weak.is_some())
        {
            return Err("constant raw reference requires an ordinary static symbol".into());
        }
        // Mutable Rust storage is validated by its initializer. The unsafe
        // ordinary foreign declaration provides the corresponding typed
        // address contract, but never its contents for constant execution.
        Ok(true)
    }
    pub(super) fn check_raw_write(&mut self, place: Resolved) -> Result<(), Failure> {
        if let Some(selected) = self.byte_place(place)? {
            self.check_typed_write_authority(
                place.address,
                selected.root,
                selected.offset,
                selected.ty,
            )?;
            return self.check_byte_access(place, selected, false);
        }
        let access = place
            .raw
            .ok_or("constant raw write lacks its access anchor")?;
        let (root, path) = self.path(place.address)?.fields_only()?;
        self.check_raw_access(
            Resolved {
                ty: place.union.map_or(place.ty, |union| union.owner),
                union: None,
                ..place
            },
            access,
            root,
            &path,
            true,
        )
    }
    fn check_raw_access(
        &mut self,
        place: Resolved,
        access: RawAccess,
        root: LocationId,
        path: &[u64],
        write: bool,
    ) -> Result<(), Failure> {
        let root_ty = Reader::new(self.evaluator.facts()).location(root)?.ty;
        let root_layout = self.footprint(root_ty)?;
        let (ty, offset) = self.storage_offset(root_ty, path)?;
        if !Reader::new(self.evaluator.facts()).same_storage_type(ty, place.ty) {
            return Err(
                "raw pointer type reinterpretation in constant execution is not implemented".into(),
            );
        }
        let target = self.footprint(ty)?;
        if offset
            .checked_add(target.size)
            .is_none_or(|end| end > root_layout.size)
        {
            return Err(if write {
                "constant write is outside allocation bounds"
            } else {
                "constant read is outside allocation bounds"
            }
            .into());
        }
        if write {
            self.check_raw_write_authority(place.address, root, &(offset..offset + target.size))?;
        }
        self.check_raw_anchor(access, root, root_ty, root_layout, write, false)
    }
    fn check_raw_anchor(
        &mut self,
        access: RawAccess,
        root: LocationId,
        root_ty: TypeId,
        root_layout: crate::sema::values::StorageLayout,
        write: bool,
        product_only: bool,
    ) -> Result<(), Failure> {
        let location = access
            .location
            .ok_or("constant pointer has no allocation provenance")?;
        let (base, path) = self
            .path(crate::sema::values::Constant::pointer(location))?
            .fields_only()?;
        if base != root {
            return Err("constant raw target differs from selected allocation".into());
        }
        let (ty, offset, _) =
            self.storage_coordinates_for::<false>(root_ty, &path, product_only)?;
        if !Reader::new(self.evaluator.facts()).same_storage_type(ty, access.ty) {
            return Err(
                "raw pointer type reinterpretation in constant execution is not implemented".into(),
            );
        }
        let target = self.footprint(ty)?;
        if offset
            .checked_add(target.size)
            .is_none_or(|end| end > root_layout.size)
        {
            return Err("constant raw target is outside allocation bounds".into());
        }
        if access.alignment == RawAlignment::Required
            && (root_layout.align < target.align || !offset.is_multiple_of(u64::from(target.align)))
        {
            return Err(if write {
                "constant raw pointer write is unaligned"
            } else {
                "constant raw pointer read is unaligned"
            }
            .into());
        }
        Ok(())
    }
}
