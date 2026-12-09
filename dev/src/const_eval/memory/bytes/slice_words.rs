//! Slice and str references validate initialized elements in their retained range.
use super::{Constant, Failure, Machine, Read, Reader, TypeId};
use crate::{
    const_eval::{memory::Range, static_reads::ReadPurpose},
    sema::values::{Origin, StoredShape},
};
impl Machine<'_, '_> {
    pub(super) fn validate_cstr_word_reference(
        &mut self,
        value: Constant,
        referent: TypeId,
        profile: crate::sema::compiler_items::c_strings::LiteralProfile,
        mutable: bool,
    ) -> Result<Read<Constant>, Failure> {
        self.charge(1)?;
        self.path(value)?;
        let (target, metadata) = self.evaluator.pointer_words(value)?;
        let crate::sema::values::WordTarget::Value(pointer) = target else {
            return Err("CStr reference lacks its actual data word".into());
        };
        let Some(crate::sema::values::Metadata::Length(length)) = metadata else {
            return Err("CStr reference lacks its actual length metadata".into());
        };
        let (address, work) = self
            .evaluator
            .word_address(pointer, self.limits.steps.saturating_sub(self.work.steps))?;
        self.charge(work)?;
        let root_ty = Reader::new(self.evaluator.facts())
            .location(address.root())?
            .ty;
        self.footprint(root_ty)?;
        // Authenticate the same finite nominal/backing relation before validating
        // its actual slice field. The internal slice is not the returned type.
        let nominal = self
            .evaluator
            .word_sequence_range(address, length, referent)?;
        let slice = Reader::new(self.evaluator.facts()).stored_child(profile.referent, None, 0)?;
        if !matches!(self.evaluator.facts().types.kind(slice), Some(crate::types::Kind::Slice(element)) if element == profile.element)
        {
            return Err("CStr reference differs from its actual character-slice field".into());
        }
        let selected = self.evaluator.word_sequence_range(address, length, slice)?;
        Ok(
            match self.validate_sequence_word_reference(selected, slice, mutable)? {
                Read::Pending => Read::Pending,
                Read::Value(_) => Read::Value(if mutable {
                    nominal
                } else {
                    self.evaluator.share_reference(nominal, referent)?
                }),
            },
        )
    }
    pub(in crate::const_eval) fn checked_sequence_reference(
        &mut self,
        place: crate::const_eval::memory::Resolved,
        mutable: bool,
        cstr: Option<crate::sema::compiler_items::c_strings::LiteralProfile>,
    ) -> Result<Option<Constant>, Failure> {
        let access = place
            .raw
            .ok_or("constant sequence reference lacks its raw anchor")?;
        if access.ty != place.ty
            || access.location != place.address.location()
            || place.union.is_some()
        {
            return Err("constant sequence reference differs from its raw anchor".into());
        }
        if let Some(profile) = cstr {
            return self
                .validate_cstr_word_reference(place.address, place.ty, profile, mutable)
                .map(|value| match value {
                    Read::Pending => None,
                    Read::Value(value) => Some(value),
                });
        }
        self.path(place.address)?;
        let (target, metadata) = self.evaluator.pointer_words(place.address)?;
        let crate::sema::values::WordTarget::Value(pointer) = target else {
            return Err("constant sequence reference lacks a data pointer".into());
        };
        let Some(crate::sema::values::Metadata::Length(length)) = metadata else {
            return Err("constant sequence reference lacks length metadata".into());
        };
        let (address, work) = self
            .evaluator
            .word_address(pointer, self.limits.steps.saturating_sub(self.work.steps))?;
        self.charge(work)?;
        let selected = self.reconstruct_sequence_word(address, place.ty, length, true)?;
        Ok(
            match self.validate_sequence_reference(selected, place.ty, mutable, true)? {
                Read::Pending => None,
                Read::Value(value) => Some(value),
            },
        )
    }
    pub(super) fn validate_sequence_word_reference(
        &mut self,
        address: Constant,
        ty: TypeId,
        mutable: bool,
    ) -> Result<Read<Constant>, Failure> {
        self.validate_sequence_reference(address, ty, mutable, false)
    }

    fn validate_sequence_reference(
        &mut self,
        address: Constant,
        ty: TypeId,
        mutable: bool,
        address_edge: bool,
    ) -> Result<Read<Constant>, Failure> {
        if let Some(sequence) = self.selected_byte_sequence(address, ty)? {
            return self.check_byte_sequence_reference(address, ty, sequence, mutable);
        }
        let path = self.path(address)?;
        // Array unsizing may retain the original zero-offset place. Its actual
        // metadata selects a prefix; the backing, element, bounds and validity
        // checks below remain mandatory, as for an explicit range projection.
        let range = path
            .range()?
            .or_else(|| address.length().map(|length| Range { from: 0, length }))
            .ok_or("symbolic slice reference lacks its normalized range")?;
        if address.length() != Some(range.length) {
            return Err("symbolic slice metadata differs from its retained range".into());
        }
        let location = Reader::new(self.evaluator.facts()).location(path.root)?;
        let cyclic = if let Origin::Static(id) = location.origin {
            self.check_static_read(id)?;
            self.active_initializers.contains(&id)
        } else {
            false
        };
        let root = self.footprint(location.ty)?;
        let (stored, offset, _) =
            self.storage_coordinates_for::<false>(location.ty, &path.fields, cyclic)?;
        let expected = Reader::new(self.evaluator.facts()).sequence_element(ty)?;
        let StoredShape::Array {
            element,
            stride,
            length,
        } = Reader::new(self.evaluator.facts()).storage_shape(stored)?
        else {
            return Err("symbolic slice validity requires original array storage".into());
        };
        let reader = Reader::new(self.evaluator.facts());
        let exact = reader.same_storage_type(element, expected);
        if cyclic
            && !(address_edge
                && !mutable
                && exact
                && matches!(
                    self.evaluator.facts().types.kind(ty),
                    Some(crate::types::Kind::Slice(_))
                ))
        {
            return Err(
                "cyclic static slice references require an exact typed product range".into(),
            );
        }
        if (!exact && !reader.byte_reinterpretation(element, expected))
            || range
                .from
                .checked_add(range.length)
                .is_none_or(|end| end > length)
        {
            return Err(
                "symbolic slice reference differs from its backing element or bounds".into(),
            );
        }
        let leaf = self.footprint(element)?;
        let start = stride
            .checked_mul(range.from)
            .and_then(|n| offset.checked_add(n))
            .ok_or("symbolic slice byte offset overflow")?;
        let end = stride
            .checked_mul(range.length)
            .and_then(|n| start.checked_add(n))
            .ok_or("symbolic slice byte extent overflow")?;
        if end > root.size {
            return Err("symbolic slice reference exceeds allocation bounds".into());
        }
        if mutable {
            self.check_raw_write_authority(address, path.root, &(start..end))?;
        }
        if root.align < leaf.align || !start.is_multiple_of(u64::from(leaf.align)) {
            return Err("constant symbolic slice reference is unaligned".into());
        }
        // A cyclic address edge does not inspect the initializer being built.
        // Its unconditional array is checked by the static's owning initializer.
        if !cyclic
            && self
                .read_storage(
                    path.root,
                    &path.fields,
                    Some(range),
                    ty,
                    ReadPurpose::ReferenceValidation,
                )?
                .is_none()
        {
            return Ok(Read::Pending);
        }
        Ok(Read::Value(if mutable {
            address
        } else {
            self.evaluator.share_reference(address, ty)?
        }))
    }
}
