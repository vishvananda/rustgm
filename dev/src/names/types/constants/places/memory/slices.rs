use super::{
    ConstantPointer, Evaluation, Extent, Image, IntType, NonZeroU32, Place, PointerAddress,
    Primitive, RawPlace, Result, Shape, Site, StorageProjection, TypeId, TypedCrate, Value, store,
};

impl TypedCrate {
    /// A pointer to a slice, a `str` or a struct ending in one stores its
    /// data address and its length in separate words. Returns the element
    /// type the length counts.
    pub(in crate::names::types) fn length_pointer_element(&self, ty: TypeId) -> Option<TypeId> {
        let types = &self.types;
        let (Shape::Pointer(_, target) | Shape::Reference(_, _, target)) = types.get(ty) else {
            return None;
        };
        self.tail_element(target)
    }

    pub(super) fn tail_element(&self, target: TypeId) -> Option<TypeId> {
        let types = &self.types;
        match types.get(self.aggregates.terminal_storage(types, target)?) {
            Shape::Slice(element) => Some(element),
            Shape::Primitive(Primitive::Str) => Some(Primitive::Integer(IntType::U8).ty()),
            _ => None,
        }
    }
}

impl Evaluation<'_, '_> {
    pub(super) fn decode_slice_image(
        &mut self,
        image: &Image,
        offset: usize,
        ty: TypeId,
        element: TypeId,
        source: Site,
    ) -> Result<Value> {
        let error = |message| self.checker.error(source, message);
        if let Ok(Some(value)) = image.pointer(offset, 16, |a, b| self.same_provenance(a, b)) {
            return Ok(value);
        }
        let word = image
            .pointer(offset, 8, |a, b| self.same_provenance(a, b))
            .map_err(error)?;
        let metadata = u64::try_from(image.scalar(offset + 8, 8).map_err(error)?)?;
        let mut address = match word {
            Some(Value::Pointer(id)) => self.products.pointer(id).address,
            Some(Value::Reference(id)) => PointerAddress::Referent(id),
            None => {
                PointerAddress::Absolute(u64::try_from(image.scalar(offset, 8).map_err(error)?)?)
            }
            _ => return Err(error("constant typed load requires pointer provenance")),
        };
        let (reference, pointee) = match self.checker.typed.types.get(ty) {
            Shape::Reference(mutable, _, pointee) => (Some(mutable), Some(pointee)),
            _ => (None, None),
        };
        if reference.is_some()
            && let PointerAddress::Referent(referent) = address
        {
            // The reference uses the loaded length even when its data word
            // still points to the start of a larger allocation.
            address = PointerAddress::Subslice { referent, first: 0 };
        }
        let value = match word {
            Some(Value::Pointer(id))
                if matches!(self.products.pointer(id), ConstantPointer {
                    address: current, metadata: length
                } if current == address && length == metadata) =>
            {
                Value::Pointer(id)
            }
            _ => self.constant_pointer(ConstantPointer { address, metadata }),
        };
        if let Some((mutable, pointee)) = reference.zip(pointee) {
            let place = self.dereference_place(source, value)?;
            let place = Self::raw_slice_place(place, value);
            if matches!(
                self.checker.typed.types.get(pointee),
                Shape::Slice(_) | Shape::Primitive(Primitive::Str)
            ) {
                self.check_slice_reference(place, element, metadata, mutable, source)?;
            } else {
                self.check_tail_reference(place, pointee, element, metadata, mutable, source)?;
            }
            let borrowed = self.borrow_const_place(source, place, mutable)?;
            return Ok(self.reborrow_pointer_metadata(value, borrowed));
        }
        Ok(value)
    }

    pub(in crate::names::types::constants) fn raw_slice_place(
        mut place: Place,
        value: Value,
    ) -> Place {
        place.raw = RawPlace::Slice;
        if let Value::Pointer(id) = value {
            place.slice = NonZeroU32::new(id + 1);
        }
        place
    }

    /// A slice view whose backing place is a single element, such as a
    /// slice built from a pointer offset into an array, has no sequence
    /// storage to index. Its elements are found through its extent.
    pub(in crate::names::types::constants) fn element_backed_slice(&self, place: Place) -> bool {
        place.slice.is_some()
            && self
                .slice_view(Place {
                    slice: None,
                    ..place
                })
                .is_none()
    }

    /// Selects an element of a raw slice place, or of a safe view that is
    /// backed by a single element. The safe view keeps its permission.
    pub(in crate::names::types::constants) fn slice_element(
        &mut self,
        place: Place,
        index: u64,
        element: TypeId,
        source: Site,
    ) -> Result<Place> {
        let raw = place.raw;
        let selected = self.raw_slice_element(place, index, element, source)?;
        Ok(if raw == RawPlace::Slice {
            selected
        } else {
            Place { raw, ..selected }
        })
    }

    fn raw_slice_element(
        &mut self,
        mut place: Place,
        index: u64,
        element: TypeId,
        source: Site,
    ) -> Result<Place> {
        let view = self.slice_view(place).ok_or_else(|| {
            self.checker.error(
                source,
                "constant slice length requires initialized slice metadata",
            )
        })?;
        if index >= view.length {
            self.outcome.runtime_fault = true;
            return Err(self
                .checker
                .error(source, "constant index is out of bounds"));
        }
        let layout = self.transfer_layout(element)?;
        if index != 0 && layout.size != 0 {
            self.check_raw_lifetime(place, source)?;
        }
        let outside = |this: &Self| {
            this.checker.error(
                source,
                "constant raw slice element is outside backing bounds",
            )
        };
        let projected = if let Some(owner) = place.ty
            && let Shape::Array(stored, length) = self.checker.typed.types.get(owner)
            && stored == element
            && !place.byte_addressed
        {
            let index = view
                .first
                .checked_add(index)
                .filter(|&index| index < store::array_length(length))
                .ok_or_else(|| outside(self))?;
            place.slice = None;
            self.index_const_place(place, index, source)?
        } else if element == Primitive::Integer(IntType::U8).ty()
            && let Value::Text(text) = place.value
        {
            let index = view
                .first
                .checked_add(index)
                .filter(|&index| index < self.products.text(text).len() as u64)
                .ok_or_else(|| outside(self))?;
            place.slice = None;
            self.index_const_place(place, index, source)?
        } else {
            let extent = self.pointer_extent(place, element)?;
            let root = extent.root.ok_or_else(|| outside(self))?;
            let offset = index
                .checked_mul(layout.size)
                .and_then(|bytes| extent.offset.checked_add(bytes))
                .filter(|&offset| offset <= extent.size && layout.size <= extent.size - offset)
                .ok_or_else(|| outside(self))?;
            Place {
                origin: Some(
                    self.products
                        .location_child(root, StorageProjection::ByteOffset(extent.ty, offset)),
                ),
                ty: Some(element),
                inline_index: u64::MAX,
                byte_addressed: true,
                ..place
            }
        };
        Ok(Place {
            raw: RawPlace::Direct,
            slice: None,
            ..projected
        })
    }

    /// A published reference to a shortened or offset slice view, such as
    /// one built from raw parts, must stay inside its allocation.
    pub(in crate::names::types::constants) fn check_published_view(
        &mut self,
        root: Site,
        ty: TypeId,
        pointer: u32,
    ) -> Result<()> {
        let ConstantPointer {
            address: PointerAddress::Subslice { .. },
            metadata,
        } = self.products.pointer(pointer)
        else {
            return Ok(());
        };
        let typed = &self.checker.typed;
        let Shape::Reference(mutable, _, target) = typed.types.get(ty) else {
            return Ok(());
        };
        let Some(element) = typed.tail_element(target) else {
            return Ok(());
        };
        let tail = !matches!(
            typed.types.get(target),
            Shape::Slice(_) | Shape::Primitive(Primitive::Str)
        );
        let place = self.dereference_place(root, Value::Pointer(pointer))?;
        if tail {
            self.check_tail_reference(place, target, element, metadata, mutable, root)?;
            return Ok(());
        }
        let extent = self.pointer_extent(place, element)?;
        let layout = self.transfer_layout(element)?;
        let bytes = metadata.checked_mul(layout.size);
        self.check_reference_extent(extent, bytes, layout.align(), mutable, root)
    }

    pub(in crate::names::types::constants::places) fn check_slice_reference(
        &mut self,
        place: Place,
        element: TypeId,
        length: u64,
        mutable: bool,
        source: Site,
    ) -> Result<()> {
        let extent = self.pointer_extent(place, element)?;
        self.check_transfer_lifetime(extent, source)?;
        let layout = self.transfer_layout(element)?;
        let bytes = length.checked_mul(layout.size);
        self.check_reference_extent(extent, bytes, layout.align(), mutable, source)
    }

    /// A reference to a struct ending in a slice or `str`, read from a
    /// data word and a length, needs the struct's whole dynamic size and
    /// alignment in its storage.
    fn check_tail_reference(
        &mut self,
        place: Place,
        pointee: TypeId,
        element: TypeId,
        length: u64,
        mutable: bool,
        source: Site,
    ) -> Result<Extent> {
        let extent = self.pointer_extent(place, element)?;
        self.check_transfer_lifetime(extent, source)?;
        let layout = self.transfer_layout(element)?;
        let typed = &self.checker.typed;
        let work = self.memory_layout.get_or_insert_with(Box::default);
        work.prepare_roots(typed, self.checker.graph, std::iter::once(pointee))?;
        let plan = work
            .layouts
            .prepare_dynamic_layout(typed, pointee)
            .ok_or_else(|| {
                self.checker
                    .error(source, "unsupported constant dynamically sized layout")
            })?;
        let size = length
            .checked_mul(layout.size)
            .and_then(|bytes| plan.extend(bytes, layout.align()));
        let (bytes, align) = match size {
            Some((bytes, align)) => (Some(bytes), align),
            None => (None, layout.align()),
        };
        self.check_reference_extent(extent, bytes, align, mutable, source)?;
        Ok(extent)
    }

    /// A slice pointer viewed as a struct carries the number of elements
    /// *after* the prefix. The prefix can therefore put the last element
    /// beyond the source slice, while still inside the same allocation.
    pub(in crate::names::types::constants::places) fn project_sequence_field(
        &mut self,
        source: Site,
        place: Place,
        owner: TypeId,
        field: u32,
    ) -> Result<Option<Place>> {
        let Some(view) = self.slice_view(place) else {
            return Ok(None);
        };
        let typed = &self.checker.typed;
        let element = match place.ty.map(|ty| typed.types.get(ty)) {
            Some(Shape::Array(ty, _) | Shape::Slice(ty)) => ty,
            Some(Shape::Primitive(Primitive::Str)) => Primitive::Integer(IntType::U8).ty(),
            _ => return Ok(None),
        };
        if typed.tail_element(owner) != Some(element) {
            return Ok(None);
        }
        let target = typed.aggregates.field_type(owner, field);
        let extent =
            self.check_tail_reference(place, owner, element, view.length, false, source)?;
        let work = self
            .memory_layout
            .as_ref()
            .ok_or(super::Missing("constant memory layout"))?;
        let offset = work.layouts.field_offset(owner, field);
        if self.checker.typed.types.sized(target) {
            let Some(root) = extent.root else {
                return Ok(None);
            };
            let origin = self.products.location_child(
                root,
                StorageProjection::ByteOffset(extent.ty, extent.offset + offset),
            );
            return Ok(Some(Place {
                ty: Some(target),
                origin: Some(origin),
                slice: None,
                inline_index: u64::MAX,
                byte_addressed: true,
                ..place
            }));
        }
        if offset == 0 {
            return Ok(Some(place));
        }
        let size = self.transfer_layout(element)?.size;
        if size == 0 || !offset.is_multiple_of(size) {
            return Ok(None);
        }
        Ok(Some(self.offset_slice(
            place,
            view,
            offset / size,
            view.length,
        )))
    }

    fn check_reference_extent(
        &self,
        extent: Extent,
        bytes: Option<u64>,
        align: u32,
        mutable: bool,
        source: Site,
    ) -> Result<()> {
        if !extent.is_aligned(align) {
            let message = if mutable {
                "constant raw mutable reference is unaligned"
            } else {
                "constant raw shared reference is unaligned"
            };
            return Err(self.checker.error(source, message));
        }
        if extent.offset > extent.size
            || bytes.is_none_or(|bytes| bytes > extent.size - extent.offset)
        {
            return Err(self
                .checker
                .error(source, "constant range is out of bounds"));
        }
        Ok(())
    }
}
