use super::{
    ConstantPointer, Evaluation, Image, NonZeroU32, PointerAddress, Result, Shape, Site,
    StorageProjection, TypeId, Value,
};
use crate::names::types::layout::pointer::MetadataWord;

impl Evaluation<'_, '_> {
    fn object_pointer_shape(&self, ty: TypeId) -> Option<(TypeId, TypeId)> {
        let typed = &self.checker.typed;
        let (Shape::Pointer(_, target) | Shape::Reference(_, _, target)) = typed.types.get(ty)
        else {
            return None;
        };
        let MetadataWord::Table(object) = typed.pointee_metadata_word(target)? else {
            return None;
        };
        Some((target, object))
    }

    fn assemble_object_pointer(
        &mut self,
        data: Option<Value>,
        table: Option<Value>,
        expected: TypeId,
        source: Site,
    ) -> Result<Value> {
        let invalid = || {
            self.checker.error(
                source,
                "constant object requires a matching vtable provenance word",
            )
        };
        let Some(Value::Pointer(id)) = table else {
            return Err(invalid());
        };
        let PointerAddress::Vtable { concrete, object } = self.products.pointer(id).address else {
            return Err(invalid());
        };
        if !self.same_vtable_type(object, expected) {
            return Err(invalid());
        }
        let address = match data {
            Some(Value::Reference(id)) => PointerAddress::Referent(id),
            Some(Value::Pointer(id)) => self.products.pointer(id).address,
            _ => return Err(invalid()),
        };
        Ok(self.constant_pointer(ConstantPointer {
            address,
            metadata: u64::try_from(concrete.index())?,
        }))
    }

    pub(in crate::names::types::constants) fn same_provenance(
        &self,
        left: Value,
        right: Value,
    ) -> bool {
        if left == right {
            return true;
        }
        let address = |value| match value {
            Value::Reference(id) => Some(PointerAddress::Referent(id)),
            Value::Pointer(id) => Some(self.products.pointer(id).address),
            _ => None,
        };
        let Some((a, b)) = address(left).zip(address(right)) else {
            return false;
        };
        if let (
            PointerAddress::Vtable { concrete, object },
            PointerAddress::Vtable {
                concrete: other,
                object: target,
            },
        ) = (a, b)
        {
            return self.same_vtable_type(concrete, other) && self.same_vtable_type(object, target);
        }
        // Metadata belongs to a separate word. A shorter slice of the
        // same prefix still has exactly the same data pointer.
        let first = |word| match word {
            PointerAddress::Subslice { first, .. } => first,
            _ => 0,
        };
        let Some((lhs, rhs)) = a.referent().zip(b.referent()) else {
            return a == b;
        };
        if first(a) != first(b) {
            return false;
        }
        if lhs == rhs {
            return true;
        }
        let left = self.products.referent(lhs);
        let right = self.products.referent(rhs);
        left.writable == right.writable
            && left.inline_index == right.inline_index
            && self.same_location(left.origin, right.origin)
    }

    fn same_location(&self, left: Option<NonZeroU32>, right: Option<NonZeroU32>) -> bool {
        let Some((mut a, mut b)) = left.zip(right) else {
            return false;
        };
        // A new projection cell need not be a new address. Compare
        // paths down to the original allocation, including its lifetime.
        // Index zero and zero byte displacement leave an address intact.
        let zero = |step| {
            matches!(
                step,
                Some(StorageProjection::Index(_, 0) | StorageProjection::ByteOffset(_, 0))
            )
        };
        while a != b {
            let left = self.products.location(a);
            let right = self.products.location(b);
            match (left.parent, right.parent) {
                (Some(parent), _) if zero(left.projection) => a = parent,
                (_, Some(parent)) if zero(right.projection) => b = parent,
                (Some(x), Some(y)) if left.projection == right.projection => {
                    a = x;
                    b = y;
                }
                _ => return false,
            }
        }
        true
    }

    fn decode_image_pointer(&mut self, value: Value, ty: TypeId, source: Site) -> Result<Value> {
        match self.checker.typed.types.get(ty) {
            Shape::Reference(mutable, _, target) => {
                let mut place = self.dereference_place(source, value)?;
                if !self.checker.typed.types.sized(target) {
                    return Ok(value);
                }
                let extent = self.transfer_extent(place, target)?;
                let layout = self.image_read_layout(target, source, 0)?;
                self.check_transfer_lifetime(extent, source)?;
                self.check_byte_range(extent, layout.size, source)?;
                if !extent.is_aligned(layout.align()) {
                    return Err(self
                        .checker
                        .error(source, "constant raw byte access is unaligned"));
                }
                // The reference views its storage at its own type, as a
                // pointer cast does, so fields of `&Wrapper` read from
                // the bytes of the `&u32` it was stored as.
                self.view_raw_place(&mut place, target);
                self.borrow_const_place(source, place, mutable)
            }
            Shape::Function { .. }
                if !matches!(
                    value,
                    Value::Function(_) | Value::SpecializedFunction(_) | Value::Constructor(..)
                ) =>
            {
                Err(self.checker.error(
                    source,
                    "function pointer word lacks canonical callable identity",
                ))
            }
            _ => Ok(value),
        }
    }

    pub(super) fn encode_pointer_words(
        &mut self,
        image: &mut Image,
        offset: usize,
        size: usize,
        value: Value,
        ty: TypeId,
        source: Site,
    ) -> Result<()> {
        match value {
            Value::Pointer(_) | Value::Reference(_)
                if size == 16
                    && let Some((target, object)) = self.object_pointer_shape(ty) =>
            {
                // Data and vtable are separate relocations. Each may be
                // copied in fragments independently of the other word.
                let concrete = self.concrete_pointee(source, value, target)?;
                let table = self.vtable_word(concrete, object);
                image.write_pointer(offset, 8, value, ty);
                image.write_pointer(offset + 8, 8, table, ty);
            }
            Value::Pointer(id)
                if let PointerAddress::Absolute(address) = self.products.pointer(id).address =>
            {
                let metadata = self.products.pointer(id).metadata;
                image.write_scalar(
                    offset,
                    size,
                    u128::from(address) | u128::from(metadata) << 64,
                );
            }
            Value::Pointer(_) | Value::Reference(_)
                if self.checker.typed.length_pointer_element(ty).is_some() =>
            {
                let length = if let Value::Pointer(id) = value {
                    self.products.pointer(id).metadata
                } else {
                    // A reference to sized storage, such as a struct whose
                    // tail is an array, takes its length from that array.
                    let place = self.dereference_place(source, value)?;
                    let typed = &self.checker.typed;
                    match place
                        .ty
                        .and_then(|ty| typed.aggregates.tail_array_length(&typed.types, ty))
                    {
                        Some(length) => length,
                        None => self.constant_length(place, source)?,
                    }
                };
                image.write_pointer(offset, 8, value, ty);
                image.write_scalar(offset + 8, 8, length.into());
            }
            _ => image.write_pointer(offset, size, value, ty),
        }
        Ok(())
    }
    pub(super) fn decode_pointer_words(
        &mut self,
        image: &Image,
        offset: usize,
        size: usize,
        ty: TypeId,
        source: Site,
    ) -> Result<Value> {
        let same = |left, right| self.same_provenance(left, right);
        let error = |s| self.checker.error(source, s);
        if let Some(element) = self.checker.typed.length_pointer_element(ty) {
            return self.decode_slice_image(image, offset, ty, element, source);
        }
        if size == 16
            && let Some((_, object)) = self.object_pointer_shape(ty)
        {
            let data = image.pointer(offset, 8, same).map_err(error)?;
            let table = image.pointer(offset + 8, 8, same).map_err(error)?;
            let value = self.assemble_object_pointer(data, table, object, source)?;
            return self.decode_image_pointer(value, ty, source);
        }
        if let Some(value) = image.pointer(offset, size, same).map_err(error)? {
            return self.decode_image_pointer(value, ty, source);
        }
        let target = match self.checker.typed.types.get(ty) {
            Shape::Pointer(..) if size == 8 => None,
            Shape::Reference(_, _, target)
                if size == 8 && self.checker.typed.types.sized(target) =>
            {
                Some(target)
            }
            Shape::Function { .. } => {
                return Err(error("numeric function words lack callable provenance"));
            }
            _ => return Err(error("constant typed load requires pointer provenance")),
        };
        let address = u64::try_from(image.scalar(offset, size).map_err(error)?)?;
        if let Some(target) = target {
            let layout = self.image_read_layout(target, source, 0)?;
            let issue = if address == 0 {
                Some("constant reference is null")
            } else if !address.is_multiple_of(u64::from(layout.align())) {
                Some("constant reference is unaligned")
            } else if layout.size != 0 {
                Some("constant reference is dangling without allocation provenance")
            } else {
                None
            };
            if let Some(issue) = issue {
                return Err(self.checker.error(source, issue));
            }
        }
        Ok(self.constant_pointer(ConstantPointer {
            address: PointerAddress::Absolute(address),
            metadata: 0,
        }))
    }
}
