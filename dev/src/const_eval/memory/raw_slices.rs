//! Raw slice indexing selects a sized subobject before ordinary access checks.
use super::{
    Constant, Failure, Liveness, Machine, Origin, RawAccess, Reader, Resolved, StoragePath,
    Terminal, TypeId,
};
use crate::{sema::values::WordTarget, types::Kind};
#[cfg(test)]
#[path = "../../../tests/invariants/raw_slices.rs"]
mod tests;
impl Machine<'_, '_> {
    pub(in crate::const_eval) fn indexed_element(
        &mut self,
        place: Resolved,
        index: u64,
        result: TypeId,
    ) -> Result<Resolved, Failure> {
        if self.is_raw_slice(place) {
            return self.raw_slice_element(place, index, result);
        }
        if self.byte_projecting(place)? {
            let (element, length) = match self.evaluator.facts().types.kind(place.ty) {
                Some(Kind::Array { element, length }) => (element, length),
                Some(Kind::Slice(element)) => (
                    element,
                    place
                        .address
                        .length()
                        .ok_or("constant byte slice index lacks bounds")?,
                ),
                _ => return Err("constant byte index requires checked sequence bounds".into()),
            };
            if index >= length {
                return Err(Failure::Fault("constant index is out of bounds"));
            }
            if !Reader::new(self.evaluator.facts()).same_storage_type(element, result) {
                return Err("constant byte index differs from its checked element type".into());
            }
            let offset = self
                .footprint(element)?
                .size
                .checked_mul(index)
                .ok_or("constant byte index offset overflow")?;
            return Ok(Resolved {
                address: self.byte_address(place, offset, result)?,
                ty: result,
                raw: place.raw,
                union: None,
            });
        }
        self.project_raw_type(place)?;
        Ok(Resolved {
            address: self.evaluator.projection(place.address, index, result)?,
            ty: result,
            raw: place.raw,
            union: None,
        })
    }
    pub(super) fn is_raw_slice(&self, place: Resolved) -> bool {
        place.raw.is_some()
            && matches!(
                self.evaluator.facts().types.kind(place.ty),
                Some(Kind::Slice(_))
            )
    }
    pub(super) fn raw_slice_metadata(&mut self, place: Resolved) -> Result<(TypeId, u64), Failure> {
        self.charge(1)?;
        let access = place
            .raw
            .ok_or("constant raw slice lacks its access anchor")?;
        if place.union.is_some()
            || (!direct_slice_anchor(place, access)
                && (access.location.is_none()
                    || self.evaluator.facts().types.is_sized(access.ty) != Some(true)))
        {
            return Err("constant raw slice differs from its checked access anchor".into());
        }
        let Some(Kind::Slice(element)) = self.evaluator.facts().types.kind(place.ty) else {
            return Err("constant raw indexed place is not a slice".into());
        };
        let length = place
            .address
            .length()
            .ok_or("constant raw slice lacks length metadata")?;
        Ok((element, length))
    }
    pub(super) fn raw_slice_element(
        &mut self,
        place: Resolved,
        index: u64,
        result: TypeId,
    ) -> Result<Resolved, Failure> {
        let (element, length) = self.raw_slice_metadata(place)?;
        let access = place.raw.ok_or("constant raw slice anchor disappeared")?;
        let direct = direct_slice_anchor(place, access);
        if index >= length {
            return Err(Failure::Fault("constant index is out of bounds"));
        }
        if !Reader::new(self.evaluator.facts()).same_storage_type(element, result) {
            return Err("constant raw slice element differs from its checked type".into());
        }
        let stride = self.footprint(element)?.size;
        let displacement = index
            .checked_mul(stride)
            .filter(|&offset| i64::try_from(offset).is_ok())
            .ok_or("constant raw slice element offset exceeds allocation size")?;
        let liveness = if index == 0 || stride == 0 {
            Liveness::AddressOnly
        } else {
            Liveness::Required
        };
        let path = self.path_for(place.address, liveness, storage_path_slots())?;
        let retained = size_of::<StoragePath>()
            .div_ceil(size_of::<Constant>())
            .saturating_add(path.fields.len());
        self.reserve_cells(retained)?;
        let previous = self.slots;
        self.slots = previous
            .checked_add(retained)
            .ok_or("constant raw slice path retention overflow")?;
        let selected = (|| {
            if !direct {
                self.check_projected_slice_anchor(access, &path, liveness)?;
            }
            if matches!(path.terminal, Some(Terminal::Bytes { ty, .. }) if direct && ty == place.ty)
                && path.fields.is_empty()
            {
                return self.byte_address(place, displacement, result);
            }
            self.check_slice_storage(&path, place.address, element)?;
            if path.fields.is_empty()
                && let Some(Kind::Array {
                    element: stored, ..
                }) = self
                    .evaluator
                    .facts()
                    .types
                    .kind(Reader::new(self.evaluator.facts()).location(path.root)?.ty)
                && stored != element
                && Reader::new(self.evaluator.facts()).byte_reinterpretation(stored, element)
            {
                return self.byte_address(place, index, result);
            }
            self.slice_data_element(place.address, element, index, result)
        })();
        self.slots = previous;
        let address = selected?;
        Ok(Resolved {
            address,
            ty: result,
            union: None,
            raw: Some(if direct {
                RawAccess {
                    location: address.location(),
                    ty: result,
                    ..access
                }
            } else {
                access
            }),
        })
    }
    fn check_projected_slice_anchor(
        &mut self,
        access: RawAccess,
        path: &StoragePath,
        liveness: Liveness,
    ) -> Result<(), Failure> {
        let anchor = Constant::pointer(
            access
                .location
                .ok_or("projected raw slice lacks its backing anchor")?,
        );
        let (root, fields) = self
            .path_for(anchor, liveness, storage_path_slots())?
            .fields_only()?;
        if path.root != root
            || fields.len() >= path.fields.len()
            || !path.fields.starts_with(&fields)
        {
            return Err("constant raw slice is not a field of its backing anchor".into());
        }
        Ok(())
    }
    fn check_slice_storage(
        &mut self,
        path: &StoragePath,
        address: Constant,
        element: TypeId,
    ) -> Result<(), Failure> {
        let reader = Reader::new(self.evaluator.facts());
        let root = reader.location(path.root)?.ty;
        let declared = reader
            .location(
                address
                    .location()
                    .ok_or("constant raw slice lacks storage")?,
            )?
            .ty;
        self.footprint(root)?;
        let (actual, _) = self.storage_offset(root, &path.fields)?;
        let reader = Reader::new(self.evaluator.facts());
        if let Some(range) = path.range()? {
            let Some(Kind::Array {
                element: stored,
                length,
            }) = self.evaluator.facts().types.kind(actual)
            else {
                return Err("constant raw slice range lacks original array storage".into());
            };
            let declared_sequence = match self.evaluator.facts().types.kind(declared) {
                Some(Kind::Slice(stored)) => reader.same_storage_type(stored, element),
                Some(Kind::Array {
                    element: stored,
                    length,
                }) => length == range.length && reader.same_storage_type(stored, element),
                _ => false,
            };
            if (!reader.same_storage_type(stored, element)
                && !reader.byte_reinterpretation(stored, element))
                || range
                    .from
                    .checked_add(range.length)
                    .is_none_or(|end| end > length)
                || !declared_sequence
            {
                return Err(
                    "constant raw slice range differs from its stored element or bounds".into(),
                );
            }
        } else if !reader.same_storage_type(actual, declared) {
            return Err("constant raw slice data differs from its declared storage".into());
        }
        Ok(())
    }
    fn slice_data_element(
        &mut self,
        address: Constant,
        element: TypeId,
        index: u64,
        result: TypeId,
    ) -> Result<Constant, Failure> {
        let reader = Reader::new(self.evaluator.facts());
        let location = reader.location(
            address
                .location()
                .ok_or("constant raw slice lacks data provenance")?,
        )?;
        match self.evaluator.facts().types.kind(location.ty) {
            Some(Kind::Array {
                element: stored,
                length,
            }) if reader.same_storage_type(stored, element) => {
                if index >= length {
                    return Err(Failure::Fault(
                        "constant raw slice element is outside backing bounds",
                    ));
                }
                self.evaluator.projection(address, index, result)
            }
            Some(Kind::Slice(stored)) if reader.same_storage_type(stored, element) => {
                let Origin::Subsequence { length, .. } = location.origin else {
                    return Err("constant raw slice lacks a normalized range".into());
                };
                if index >= length {
                    return Err(Failure::Fault(
                        "constant raw slice element is outside backing bounds",
                    ));
                }
                self.evaluator.projection(address, index, result)
            }
            _ if reader.same_storage_type(location.ty, element) => {
                self.offset_slice_element(address, index, result)
            }
            Some(Kind::Adt(item, _)) if self.evaluator.unsafe_cell_item()? == Some(item) => {
                self.index_cell_slice(address, location.ty, element, index, result)
            }
            _ => Err("constant raw slice element reinterpretation is not implemented".into()),
        }
    }
    fn index_cell_slice(
        &mut self,
        address: Constant,
        cell: TypeId,
        element: TypeId,
        index: u64,
        result: TypeId,
    ) -> Result<Constant, Failure> {
        let reader = Reader::new(self.evaluator.facts());
        let crate::sema::values::StoredShape::Product {
            fields: &[array],
            union: false,
            ..
        } = reader.storage_shape(cell)?
        else {
            return Err("raw cell slice requires one actual backing field".into());
        };
        let field = reader.projection_layout(cell, 0)?;
        let Some(Kind::Array {
            element: stored,
            length,
        }) = self.evaluator.facts().types.kind(array)
        else {
            return Err("raw cell slice requires actual backing array storage".into());
        };
        if field.offset != 0 || !reader.same_storage_type(stored, element) {
            return Err("raw cell slice changed its backing array layout or element type".into());
        }
        if index >= length {
            return Err(Failure::Fault(
                "constant raw slice element is outside backing bounds",
            ));
        }
        // The projection keeps the shared-write restriction of the original
        // address. It only identifies the physical array under the raw view.
        self.charge(1)?;
        let backing = self.evaluator.projection(address, 0, array)?;
        self.evaluator.projection(backing, index, result)
    }
    fn offset_slice_element(
        &mut self,
        address: Constant,
        index: u64,
        result: TypeId,
    ) -> Result<Constant, Failure> {
        let reader = Reader::new(self.evaluator.facts());
        let location = reader.location(
            address
                .location()
                .ok_or("constant raw slice lacks data provenance")?,
        )?;
        if let Origin::Projection { .. } = location.origin {
            let (parent, start) = address.projection_parent(reader)?;
            let owner = reader
                .location(
                    parent
                        .location()
                        .ok_or("constant raw slice lacks its array parent")?,
                )?
                .ty;
            if let Some(Kind::Array { element, length }) = self.evaluator.facts().types.kind(owner)
                && reader.same_storage_type(element, result)
            {
                let selected =
                    start
                        .checked_add(index)
                        .filter(|&n| n < length)
                        .ok_or(Failure::Fault(
                            "constant raw slice element is outside backing bounds",
                        ))?;
                return self.evaluator.projection(parent, selected, result);
            }
        }
        if index != 0 {
            return Err("constant raw slice offset requires contiguous array storage".into());
        }
        let (WordTarget::Value(value), _) = self.evaluator.pointer_words(address)? else {
            return Err("constant raw slice data is not a pointer word".into());
        };
        Ok(value)
    }
}

fn direct_slice_anchor(place: Resolved, access: RawAccess) -> bool {
    access.ty == place.ty && access.location == place.address.location()
}

const fn storage_path_slots() -> usize {
    size_of::<StoragePath>().div_ceil(size_of::<Constant>())
}
