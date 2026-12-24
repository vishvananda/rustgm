use super::{
    ConstantPointer, Evaluation, Extent, IntType, Missing, Place, PointerAddress, Primitive,
    Result, Shape, Site, StorageProjection, TypeId, Value, store,
};

#[derive(Clone, Copy)]
enum Displacement {
    InBounds(i64),
    Wrapping(u64),
}

enum PointerLocation {
    Absolute(u64),
    Allocation(Extent),
}

impl Evaluation<'_, '_> {
    pub(in crate::names::types::constants) fn const_pointer_difference(
        &mut self,
        source: Site,
        (left, right): (Value, Value),
        ty: TypeId,
        unsigned: bool,
    ) -> Result<Value> {
        let stride = self.transfer_layout(ty)?.size;
        if stride == 0 {
            return Err(self.checker.error(
                source,
                "constant pointer distance through a zero-sized type",
            ));
        }
        let a = self.pointer_location(left, ty, source)?;
        let b = self.pointer_location(right, ty, source)?;
        let distance = match (a, b) {
            (PointerLocation::Absolute(a), PointerLocation::Absolute(b)) if a == b => 0,
            (PointerLocation::Allocation(a), PointerLocation::Allocation(b))
                if a.root.is_some() && a.root == b.root =>
            {
                if a.offset != b.offset {
                    self.check_transfer_lifetime(a, source)?;
                    if a.offset > a.size || b.offset > b.size {
                        return Err(self.checker.error(
                            source,
                            "constant pointer distance exceeds allocation bounds",
                        ));
                    }
                }
                i128::from(a.offset) - i128::from(b.offset)
            }
            _ => {
                return Err(self.checker.error(
                    source,
                    "constant pointer distance requires a shared allocation",
                ));
            }
        };
        if unsigned && distance < 0 {
            return Err(self
                .checker
                .error(source, "constant unsigned pointer distance is negative"));
        }
        if distance.unsigned_abs() > i64::MAX as u128 || distance % i128::from(stride) != 0 {
            return Err(self.checker.error(
                source,
                "constant pointer distance is not an exact isize-sized element distance",
            ));
        }
        let elements = i64::try_from(distance / i128::from(stride))?;
        Ok(Value::scalar(u128::from(u64::from_ne_bytes(
            elements.to_ne_bytes(),
        ))))
    }

    pub(in crate::names::types::constants) fn const_pointer_comparison(
        &mut self,
        source: Site,
        (left, right): (Value, Value),
        ty: TypeId,
    ) -> Result<Value> {
        use PointerLocation::{Absolute, Allocation};
        let a = self.pointer_location(left, ty, source)?;
        let b = self.pointer_location(right, ty, source)?;
        let result = match (a, b) {
            (Absolute(a), Absolute(b)) => u128::from(a == b),
            (Allocation(a), Absolute(b)) | (Absolute(b), Allocation(a)) => {
                let shifted = a.offset.wrapping_sub(b);
                if shifted <= a.size || !shifted.is_multiple_of(u64::from(a.align)) {
                    0
                } else {
                    2
                }
            }
            (Allocation(a), Allocation(b)) => {
                let align = u64::from(a.align.min(b.align));
                let static_root = |extent: Extent| {
                    extent
                        .root
                        .is_some_and(|id| self.products.location(id).root.is_static())
                };
                if a.offset % align != b.offset % align {
                    0
                } else if static_root(a) && static_root(b) {
                    if a.root == b.root {
                        u128::from(a.offset == b.offset)
                    } else if a.offset < a.size && b.offset < b.size {
                        0
                    } else {
                        2
                    }
                } else {
                    2
                }
            }
        };
        Ok(Value::scalar(result))
    }

    fn pointer_location(
        &mut self,
        pointer: Value,
        ty: TypeId,
        source: Site,
    ) -> Result<PointerLocation> {
        if let Value::Pointer(id) = pointer
            && let PointerAddress::Absolute(address) = self.products.pointer(id).address
        {
            return Ok(PointerLocation::Absolute(address));
        }
        let place = self.dereference_place(source, pointer)?;
        self.pointer_extent(place, ty)
            .map(PointerLocation::Allocation)
    }

    pub(in crate::names::types::constants) fn const_offset_stride(
        &mut self,
        element_ty: TypeId,
    ) -> Result<u64> {
        Ok(self.transfer_layout(element_ty)?.size)
    }

    pub(in crate::names::types::constants) fn const_offset_pointer(
        &mut self,
        source: Site,
        pointer: Value,
        element_ty: TypeId,
        displacement: u64,
    ) -> Result<Value> {
        self.displace_pointer(
            source,
            pointer,
            element_ty,
            Displacement::Wrapping(displacement),
        )
    }

    pub(in crate::names::types::constants) fn const_checked_offset(
        &mut self,
        source: Site,
        pointer: Value,
        element_ty: TypeId,
        (count, stride): (i128, u64),
    ) -> Result<Value> {
        let displacement = count
            .checked_mul(i128::from(stride))
            .and_then(|bytes| i64::try_from(bytes).ok())
            .ok_or_else(|| {
                self.checker
                    .error(source, "constant pointer offset exceeds isize")
            })?;
        if displacement == 0 {
            return Ok(pointer);
        }
        self.displace_pointer(
            source,
            pointer,
            element_ty,
            Displacement::InBounds(displacement),
        )
    }

    pub(in crate::names::types::constants) fn const_slice_element(
        &mut self,
        source: Site,
        slice: Value,
        index: u64,
        element_ty: TypeId,
        result: TypeId,
    ) -> Result<Value> {
        let length = if let Value::Pointer(id) = slice {
            self.products.pointer(id).metadata
        } else {
            let place = self.dereference_place(source, slice)?;
            self.constant_length(place, source)?
        };
        if index >= length {
            return Err(self
                .checker
                .error(source, "constant unchecked slice index is out of bounds"));
        }
        let layout = self.transfer_layout(element_ty)?;
        if layout.size == 0
            && let Value::Pointer(id) = slice
            && let PointerAddress::Absolute(address) = self.products.pointer(id).address
            && address != 0
            && address % u64::from(layout.align()) == 0
            && matches!(self.checker.typed.types.get(result), Shape::Pointer(..))
        {
            return Ok(self.constant_pointer(ConstantPointer {
                address: PointerAddress::Absolute(address),
                metadata: 0,
            }));
        }
        let displacement = index
            .checked_mul(layout.size)
            .and_then(|delta| i64::try_from(delta).ok())
            .ok_or_else(|| {
                self.checker
                    .error(source, "constant slice displacement exceeds isize")
            })?;
        let pointer = self.displace_pointer(
            source,
            slice,
            element_ty,
            Displacement::InBounds(displacement),
        )?;
        let place = self.dereference_place(source, pointer)?;
        let extent = self.transfer_extent(place, element_ty)?;
        self.check_transfer_lifetime(extent, source)?;
        self.check_transfer_range(extent, layout.size, source)?;
        if let Shape::Reference(mutable, ..) = self.checker.typed.types.get(result) {
            if !extent.is_aligned(layout.align()) {
                return Err(self
                    .checker
                    .error(source, "constant slice element reference is unaligned"));
            }
            self.borrow_const_place(source, place, mutable)
        } else {
            Ok(pointer)
        }
    }

    fn displace_pointer(
        &mut self,
        source: Site,
        pointer: Value,
        element_ty: TypeId,
        displacement: Displacement,
    ) -> Result<Value> {
        if let Value::Pointer(id) = pointer
            && let PointerAddress::Absolute(address) = self.products.pointer(id).address
        {
            let Displacement::Wrapping(displacement) = displacement else {
                return Err(self.checker.error(
                    source,
                    "constant in-bounds pointer requires a backing allocation",
                ));
            };
            return Ok(self.constant_pointer(ConstantPointer {
                address: PointerAddress::Absolute(address.wrapping_add(displacement)),
                metadata: 0,
            }));
        }
        let place = self.dereference_place(source, pointer)?;
        let extent = self.pointer_extent(place, element_ty)?;
        let root = extent.root.ok_or_else(|| {
            self.checker
                .error(source, "constant pointer has no backing allocation")
        })?;
        let start = extent.offset;
        let bytes = match displacement {
            Displacement::InBounds(delta) => {
                self.check_transfer_lifetime(extent, source)?;
                start
                    .checked_add_signed(delta)
                    .filter(|&end| start <= extent.size && end <= extent.size)
                    .ok_or_else(|| {
                        self.checker
                            .error(source, "constant pointer offset is out of bounds")
                    })?
            }
            Displacement::Wrapping(delta) => start.wrapping_add(delta),
        };
        let heap = self
            .products
            .heap_allocation(self.products.location(root).root)
            .is_some();
        let (origin, byte_addressed) = if bytes == 0 && extent.ty == element_ty && !heap {
            (root, false)
        } else if let Shape::Array(element, len) = self.checker.typed.types.get(extent.ty)
            && element == element_ty
            && let size = self.transfer_layout(element_ty)?.size
            && size != 0
            && bytes % size == 0
            && bytes / size < store::array_length(len)
        {
            (
                self.products
                    .location_child(root, StorageProjection::Index(extent.ty, bytes / size)),
                false,
            )
        } else {
            (
                self.products
                    .location_child(root, StorageProjection::ByteOffset(extent.ty, bytes)),
                true,
            )
        };
        let writable = place.writable;
        let place = Place {
            origin: Some(origin),
            ty: Some(element_ty),
            byte_addressed,
            writable,
            ..Place::owned(Value::Unfilled)
        };
        let Value::Reference(referent) = self.borrow_const_place(source, place, writable)? else {
            unreachable!()
        };
        Ok(self.constant_pointer(ConstantPointer {
            address: PointerAddress::Referent(referent),
            metadata: 0,
        }))
    }

    pub(super) fn pointer_extent(&mut self, mut place: Place, ty: TypeId) -> Result<Extent> {
        let slice_offset = if place.slice.is_some() {
            let view = self
                .slice_view(place)
                .ok_or(Missing("constant slice view"))?;
            if view.first == 0 {
                0
            } else {
                let place_ty = place.ty.ok_or(Missing("type of a constant place"))?;
                let element = match self.checker.typed.types.get(place_ty) {
                    Shape::Array(element, _) | Shape::Slice(element) => element,
                    Shape::Primitive(Primitive::Str) => Primitive::Integer(IntType::U8).ty(),
                    _ => self
                        .checker
                        .typed
                        .tail_element(place_ty)
                        .unwrap_or(place_ty),
                };
                view.first.wrapping_mul(self.transfer_layout(element)?.size)
            }
        } else {
            0
        };
        place.slice = None;
        place.origin = place.projection_base(&mut self.products, &self.checker.typed.types);
        let mut extent = self.transfer_extent(place, ty)?;
        extent.offset = extent.offset.wrapping_add(slice_offset);
        Ok(extent)
    }

    pub(in crate::names::types::constants) fn read_byte_place(
        &mut self,
        place: Place,
        source: Site,
    ) -> Result<Value> {
        let ty = self.byte_place_type(place)?;
        let extent = self.transfer_extent(place, ty)?;
        let width = self.transfer_layout(ty)?.size;
        self.check_transfer_storage(place, extent, width, source, false)?;
        self.check_transfer_range(extent, width, source)?;
        self.decode_transfer(place, extent, ty, source)
    }

    pub(in crate::names::types::constants::places) fn write_byte_place(
        &mut self,
        place: Place,
        value: Value,
        source: Site,
    ) -> Result<()> {
        let ty = self.byte_place_type(place)?;
        let extent = self.transfer_extent(place, ty)?;
        let width = self.transfer_layout(ty)?.size;
        self.check_transfer_storage(place, extent, width, source, true)?;
        self.check_transfer_range(extent, width, source)?;
        self.write_image_place(place, value, source)
    }

    pub(super) fn byte_place_type(&self, place: Place) -> Result<TypeId> {
        let owner = place.ty.ok_or(Missing("type of a constant place"))?;
        if place.inline_index == u64::MAX {
            return Ok(owner);
        }
        let Shape::Array(element, _) = self.checker.typed.types.get(owner) else {
            return Err(Missing("array type of an indexed constant place").into());
        };
        Ok(element)
    }

    pub(super) fn decode_transfer(
        &mut self,
        place: Place,
        extent: Extent,
        ty: TypeId,
        source: Site,
    ) -> Result<Value> {
        let value = self.image_root_value(extent, place, source)?;
        self.decode_transfer_value(value, extent, ty, source)
    }

    pub(super) fn decode_transfer_value(
        &mut self,
        value: Value,
        extent: Extent,
        ty: TypeId,
        source: Site,
    ) -> Result<Value> {
        let offset = usize::try_from(extent.offset)?;
        if let Value::Image(id) = value {
            self.decode_saved_image(id, offset, ty, source)
        } else {
            let image = self.image_with_value(extent.size, value, extent.ty, source)?;
            self.decode_image(&image, offset, ty, source, 0)
        }
    }
}
