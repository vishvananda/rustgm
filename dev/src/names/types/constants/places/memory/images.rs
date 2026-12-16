use super::{
    AggregateOp, ConstantPointer, Evaluation, Extent, HashSet, Key, Layout, LocationRoot, Missing,
    NonZeroU32, Place, PointerAddress, Primitive, Result, Sequence, Shape, Site, StorageProjection,
    TypeId, Value, store,
};
use crate::names::types::constants::image::{Image, MAX_BYTES};

impl Evaluation<'_, '_> {
    pub(in crate::names::types::constants) fn project_image(
        &mut self,
        id: u32,
        projection: StorageProjection,
        source: Site,
    ) -> Result<Value> {
        let (owner, variant, index) = match projection {
            StorageProjection::Field(owner, AggregateOp::TupleField(index)) => {
                (owner, None, index as usize)
            }
            StorageProjection::Index(owner, index) => (owner, None, usize::try_from(index)?),
            StorageProjection::Field(owner, AggregateOp::Field(field)) => {
                self.transfer_layout(owner)?;
                let offset = self
                    .memory_layout
                    .as_ref()
                    .ok_or(Missing("constant memory layout"))?
                    .layouts
                    .field_offset(owner, field);
                let ty = self.checker.typed.aggregates.field_type(owner, field);
                return self.decode_saved_image(id, usize::try_from(offset)?, ty, source);
            }
            _ => unreachable!(),
        };
        self.transfer_layout(owner)?;
        let (ty, offset) = self.image_field(owner, variant, index, source)?;
        self.decode_saved_image(id, offset, ty, source)
    }

    pub(in crate::names::types::constants) fn read_union_image(
        &mut self,
        owner: TypeId,
        value: Value,
        ty: TypeId,
        source: Site,
    ) -> Result<Value> {
        let Value::Product(id) = value else {
            unreachable!()
        };
        let Sequence::Union(field, value) = self.products.product(id).1 else {
            unreachable!()
        };
        let active = self.checker.typed.aggregates.field_type(owner, field);
        let size = self
            .transfer_layout(active)?
            .size
            .max(self.transfer_layout(ty)?.size);
        let image = self.image_with_value(size, value, active, source)?;
        self.decode_image(&image, 0, ty, source, 0)
    }

    pub(super) fn image_root_value(
        &mut self,
        extent: Extent,
        place: Place,
        source: Site,
    ) -> Result<Value> {
        let Some(id) = extent.root else {
            return Ok(place.value);
        };
        match self.products.location(id).root {
            LocationRoot::Local(slot) => Ok(self.live_local(id, slot).unwrap_or(Value::Unfilled)),
            LocationRoot::Referent(id) => Ok(self.products.referent(id).value),
            LocationRoot::Static(initializer) => {
                let floor = self.tasks.len();
                self.tasks
                    .push(super::super::super::Task::Need(Key::Initializer(
                        initializer as usize,
                    )));
                self.evaluate_tasks_above(source, false, floor)
            }
            LocationRoot::ImportedStatic(def) => self.read_imported_static(def, source),
        }
    }

    pub(in crate::names::types::constants) fn image_with_value(
        &mut self,
        size: u64,
        value: Value,
        ty: TypeId,
        source: Site,
    ) -> Result<Image> {
        let mut image = self.new_uninitialized_image(size, source)?;
        self.encode_image(&mut image, 0, value, ty, source, 0)?;
        Ok(image)
    }

    pub(super) fn new_uninitialized_image(&self, size: u64, source: Site) -> Result<Image> {
        if size > MAX_BYTES {
            return Err(self
                .checker
                .error(source, "constant execution storage limit exceeded"));
        }
        Ok(Image::new(usize::try_from(size)?))
    }

    pub(super) fn edit_image(
        &mut self,
        extent: Extent,
        place: Place,
        source: Site,
        edit: impl FnOnce(&mut Self, &mut Image, usize) -> Result<()>,
    ) -> Result<()> {
        let id = extent.root.ok_or_else(|| {
            self.checker
                .error(source, "constant transfer requires addressable storage")
        })?;
        let value = self.image_root_value(extent, place, source)?;
        let (reuse, mut image) = if let Value::Image(id) = value {
            self.products.take_image(id)
        } else {
            (
                None,
                self.image_with_value(extent.size, value, extent.ty, source)?,
            )
        };
        edit(self, &mut image, usize::try_from(extent.offset)?)?;
        let value = self.products.save_image(
            reuse,
            image,
            self.active.is_empty() && !self.retaining_promotion,
        );
        self.write_const_root(self.products.location(id).root, value);
        Ok(())
    }

    pub(super) fn swap_image_regions(
        &mut self,
        (a, left): (Extent, Value),
        (b, right): (Extent, Value),
        size: u64,
        source: Site,
    ) -> Result<()> {
        let (Some(a_root), Some(b_root)) = (a.root, b.root) else {
            return Err(self
                .checker
                .error(source, "constant swap requires addressable storage"));
        };
        let offsets = (usize::try_from(a.offset)?, usize::try_from(b.offset)?);
        let size = usize::try_from(size)?;
        let temporary = self.active.is_empty() && !self.retaining_promotion;
        let a_encoded = if matches!(left, Value::Image(_)) {
            None
        } else {
            Some(self.image_with_value(a.size, left, a.ty, source)?)
        };
        if a_root == b_root {
            let (reuse, mut image) = match left {
                Value::Image(id) => self.products.take_image(id),
                _ => (None, a_encoded.ok_or(Missing("encoded left operand"))?),
            };
            image.swap_regions(None, offsets, size);
            let value = self.products.save_image(reuse, image, temporary);
            self.write_const_root(self.products.location(a_root).root, value);
            return Ok(());
        }
        let b_encoded = if matches!(right, Value::Image(_)) {
            None
        } else {
            Some(self.image_with_value(b.size, right, b.ty, source)?)
        };
        if left == right {
            self.products.share(left);
        }
        let (a_reuse, mut left) = match left {
            Value::Image(id) => self.products.take_image(id),
            _ => (None, a_encoded.ok_or(Missing("encoded left operand"))?),
        };
        let (b_reuse, mut right) = match right {
            Value::Image(id) => self.products.take_image(id),
            _ => (None, b_encoded.ok_or(Missing("encoded right operand"))?),
        };
        left.swap_regions(Some(&mut right), offsets, size);
        let left = self.products.save_image(a_reuse, left, temporary);
        let right = self.products.save_image(b_reuse, right, temporary);
        self.write_const_root(self.products.location(a_root).root, left);
        self.write_const_root(self.products.location(b_root).root, right);
        Ok(())
    }

    pub(super) fn copy_image_region(
        &mut self,
        (from, source_place): (Extent, Place),
        (to, target_place): (Extent, Place),
        size: u64,
        source: Site,
    ) -> Result<()> {
        let value = self.image_root_value(from, source_place, source)?;
        // Snapshot the range before updating its potentially identical
        // allocation. The snapshot carries uninitialized bytes and provenance.
        let mut bytes = self.new_uninitialized_image(size, source)?;
        let start = usize::try_from(from.offset)?;
        let length = usize::try_from(size)?;
        if let Value::Image(id) = value {
            bytes.copy_from(0, self.products.image(id), start, length);
        } else {
            let image = self.image_with_value(from.size, value, from.ty, source)?;
            bytes.copy_from(0, &image, start, length);
        }
        self.edit_image(to, target_place, source, |_, image, offset| {
            image.copy_from(offset, &bytes, 0, length);
            Ok(())
        })
    }

    pub(super) fn encode_image(
        &mut self,
        image: &mut Image,
        offset: usize,
        value: Value,
        ty: TypeId,
        source: Site,
        depth: usize,
    ) -> Result<()> {
        if value == Value::Unfilled {
            return Ok(());
        }
        let layout = self.image_layout(ty, source, depth)?;
        let ty = self.checker.typed.types.revealed(ty).unwrap_or(ty);
        let size = usize::try_from(layout.size)?;
        if size == 0 {
            return Ok(());
        }
        match value {
            Value::Image(id) => image.copy_from(offset, self.products.image(id), 0, size),
            Value::Text(id)
                if self.checker.typed.types.byte_array_length(ty) == Some(size as u64)
                    && self.products.text(id).len() == size =>
            {
                image.write_bytes(offset, self.products.text(id));
            }
            Value::Scalar(bits) => image.write_scalar(offset, size, u128::from_ne_bytes(bits)),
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
                if self.checker.typed.slice_pointer_element(ty).is_some() =>
            {
                let length = if let Value::Pointer(id) = value {
                    self.products.pointer(id).metadata
                } else {
                    self.constant_length(self.dereference_place(source, value)?, source)?
                };
                image.write_pointer(offset, 8, value, ty);
                image.write_scalar(offset + 8, 8, length.into());
            }
            Value::Pointer(_)
            | Value::Reference(_)
            | Value::Function(_)
            | Value::SpecializedFunction(_)
            | Value::Constructor(..) => image.write_pointer(offset, size, value, ty),
            Value::Variant(variant) => {
                self.image_tag(image, offset, ty, layout, variant, source)?;
            }
            Value::Product(id) => {
                let (variant, sequence) = self.products.product(id);
                let length = match sequence {
                    Sequence::Fields(fields) => fields.len() as u64,
                    Sequence::Repeat(_, length) => length,
                    Sequence::Union(field, value) => {
                        let field_offset = self
                            .memory_layout
                            .as_ref()
                            .ok_or(Missing("constant memory layout"))?
                            .layouts
                            .field_offset(ty, field);
                        let ty = self.checker.typed.aggregates.field_type(ty, field);
                        return self.encode_image(
                            image,
                            offset + usize::try_from(field_offset)?,
                            value,
                            ty,
                            source,
                            depth + 1,
                        );
                    }
                };
                if let Some(variant) = variant {
                    self.image_tag(image, offset, ty, layout, variant, source)?;
                }
                for index in 0..length {
                    let (child, base) =
                        self.image_field(ty, variant, usize::try_from(index)?, source)?;
                    let Some(element) = self.products.element(value, index) else {
                        unreachable!()
                    };
                    self.encode_image(image, offset + base, element, child, source, depth + 1)?;
                }
            }
            _ => {
                return Err(self.checker.error(
                    source,
                    "constant memory image requires a value with a storage layout",
                ));
            }
        }
        Ok(())
    }

    pub(in crate::names::types::constants) fn decode_image(
        &mut self,
        image: &Image,
        offset: usize,
        ty: TypeId,
        source: Site,
        depth: usize,
    ) -> Result<Value> {
        let layout = self.image_read_layout(ty, source, depth)?;
        let ty = self.checker.typed.types.revealed(ty).unwrap_or(ty);
        let size = usize::try_from(layout.size)?;
        let error = |s| self.checker.error(source, s);
        let scalar = || image.scalar(offset, size);
        let same = |left, right| self.same_provenance(left, right);
        match self.checker.typed.types.get(ty) {
            // Closure identity belongs to the type. Its bytes are exactly
            // the capture environment, including padding and provenance.
            Shape::Closure(_, _, _, environment) => {
                self.decode_image(image, offset, environment, source, depth + 1)
            }
            Shape::Pattern(base, restriction) => {
                let value = self.decode_image(image, offset, base, source, depth + 1)?;
                let valid = if let Some(id) = restriction {
                    let (Shape::Primitive(primitive), Value::Scalar(bits)) =
                        (self.checker.typed.types.get(base), value)
                    else {
                        unreachable!()
                    };
                    self.checker
                        .typed
                        .types
                        .type_patterns
                        .as_ref()
                        .ok_or(Missing("type patterns"))?
                        .get(id)
                        .admits(primitive, u128::from_ne_bytes(bits))
                } else {
                    match value {
                        Value::Scalar(bits) => u128::from_ne_bytes(bits) != 0,
                        Value::Pointer(id) => !matches!(
                            self.products.pointer(id).address,
                            PointerAddress::Absolute(0)
                        ),
                        Value::Reference(_)
                        | Value::Function(_)
                        | Value::SpecializedFunction(_)
                        | Value::Constructor(..) => true,
                        _ => {
                            return Err(self.checker.error(
                                source,
                                "constant non-null pattern requires a scalar value",
                            ));
                        }
                    }
                };
                if !valid {
                    return Err(self
                        .checker
                        .error(source, "constant typed load violates its scalar pattern"));
                }
                Ok(value)
            }
            Shape::Primitive(primitive) => {
                let bits = scalar().map_err(error)?;
                let issue = match primitive {
                    Primitive::Bool if bits > 1 => {
                        Some("constant union scalar read has invalid bool representation")
                    }
                    Primitive::Char
                        if u32::try_from(bits).ok().and_then(char::from_u32).is_none() =>
                    {
                        Some("constant union scalar read has invalid char representation")
                    }
                    _ => None,
                };
                if let Some(issue) = issue {
                    return Err(error(issue));
                }
                Ok(Value::scalar(bits))
            }
            Shape::Pointer(..) | Shape::Reference(..) | Shape::Function { .. } => {
                if let Some(element) = self.checker.typed.slice_pointer_element(ty) {
                    return self.decode_slice_image(image, offset, ty, element, source);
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
                    _ => return Err(error("constant typed load requires pointer provenance")),
                };
                let address = u64::try_from(scalar().map_err(error)?)?;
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
            Shape::Aggregate(_, nominal, ..)
                if self.checker.typed.aggregates.nominals[nominal as usize].is_union =>
            {
                let info = &self.checker.typed.aggregates;
                let variant = info.nominals[nominal as usize].variants.start;
                let fields = info.variants[variant as usize].fields.clone();
                image
                    .validate_provenance(offset, size, same)
                    .map_err(error)?;
                let mut best: Option<(u64, u32, Value)> = None;
                for field in fields {
                    let child = self.checker.typed.aggregates.field_type(ty, field);
                    let width = self.transfer_layout(child)?.size;
                    if best.is_some_and(|(previous, ..)| previous >= width) {
                        continue;
                    }
                    if let Ok(value) = self.decode_image(image, offset, child, source, depth + 1) {
                        best = Some((width, field, value));
                    }
                }
                let Some((_, field, value)) = best else {
                    return Err(self.checker.error(
                        source,
                        "constant union scalar read uses uninitialized bytes",
                    ));
                };
                Ok(self
                    .products
                    .storage(self.active.is_empty() && !self.retaining_promotion)
                    .union(variant, field, value))
            }
            Shape::Aggregate(_, nominal, ..) => {
                let info = &self.checker.typed.aggregates;
                let variants = info.nominals[nominal as usize].variants.clone();
                let niche = self
                    .memory_layout
                    .as_ref()
                    .ok_or(Missing("constant memory layout"))?
                    .layouts
                    .nullable
                    .get(&ty);
                let variant = if let Some(niche) = niche {
                    let types = &self.checker.typed.types;
                    let bytes = niche.carrier.bytes(types);
                    match image.scalar(offset, bytes) {
                        Ok(bits) => {
                            niche.decoded(variants.clone(), bits, u32::try_from(bytes * 8)?)
                        }
                        Err(_)
                            if matches!(
                                types.get(niche.carrier.base),
                                Shape::Pointer(..) | Shape::Reference(..) | Shape::Function { .. }
                            ) && image
                                .pointer(offset, bytes, same)
                                .map_err(error)?
                                .is_some() =>
                        {
                            niche.primary
                        }
                        Err(message) => return Err(error(message)),
                    }
                } else if let Some(tag) = layout.tag {
                    let bits = image
                        .scalar(offset, (tag.width() / 8) as usize)
                        .map_err(error)?;
                    self.image_variant(nominal, bits, tag.width(), source)?
                } else {
                    variants.start
                };
                let count = self.checker.typed.aggregates.variants[variant as usize]
                    .fields
                    .len();
                self.decode_image_fields(image, (offset, ty, Some(variant)), count, source, depth)
            }
            Shape::Array(_, length) => self.decode_image_fields(
                image,
                (offset, ty, None),
                usize::try_from(store::array_length(length))?,
                source,
                depth,
            ),
            Shape::Tuple(fields) => {
                let count = self.checker.typed.types.lists.get(fields).len();
                self.decode_image_fields(image, (offset, ty, None), count, source, depth)
            }
            _ => Err(error(
                "constant memory image requires a value with a storage layout",
            )),
        }
    }

    fn decode_image_pointer(&mut self, value: Value, ty: TypeId, source: Site) -> Result<Value> {
        match self.checker.typed.types.get(ty) {
            Shape::Reference(mutable, _, target) => {
                let place = self.dereference_place(source, value)?;
                if !self.checker.typed.types.sized(target) {
                    return Ok(value);
                }
                let extent = self.transfer_extent(place, target)?;
                let layout = self.image_read_layout(target, source, 0)?;
                self.check_transfer_lifetime(extent, source)?;
                self.check_transfer_range(extent, layout.size, source)?;
                if !extent.is_aligned(layout.align()) {
                    let message = if mutable {
                        "constant raw mutable reference is unaligned"
                    } else {
                        "constant raw shared reference is unaligned"
                    };
                    return Err(self.checker.error(source, message));
                }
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

    fn image_read_layout(&mut self, ty: TypeId, source: Site, depth: usize) -> Result<Layout> {
        let layout = self.image_layout(ty, source, depth)?;
        if !layout.inhabited() {
            return Err(self
                .checker
                .error(source, "constant read requires inhabited storage"));
        }
        Ok(layout)
    }

    pub(super) fn validate_memory_references(
        &mut self,
        ty: TypeId,
        value: Value,
        source: Site,
    ) -> Result<()> {
        let mut next = Some((ty, value));
        let mut pending = Vec::new();
        let mut products = HashSet::default();
        let mut views = HashSet::default();
        while let Some((ty, value)) = next.take().or_else(|| pending.pop()) {
            let ty = self.checker.typed.types.revealed(ty).unwrap_or(ty);
            if let Value::Product(id) = value {
                if !products.insert((ty, id)) {
                    continue;
                }
                let (variant, fields) = self.products.product(id);
                let typed = &self.checker.typed;
                let layouts = &self
                    .memory_layout
                    .as_ref()
                    .ok_or(Missing("constant memory layout"))?
                    .layouts;
                let child = |index| {
                    typed
                        .constant_element_type(ty, variant, index)
                        .filter(|&ty| layouts.get(ty).is_none_or(Layout::references))
                };
                match fields {
                    Sequence::Fields(fields) => {
                        pending.extend(
                            fields
                                .iter()
                                .enumerate()
                                .filter_map(|(index, &value)| child(index).map(|ty| (ty, value))),
                        );
                    }
                    Sequence::Repeat(value, count) if count != 0 => {
                        if let Some(ty) = child(0) {
                            pending.push((ty, value));
                        }
                    }
                    _ => {}
                }
            } else if let Shape::Reference(false, _, target) = self.checker.typed.types.get(ty)
                && self.checker.typed.types.sized(target)
                && let Some(value) =
                    self.read_shared_memory_view(value, target, source, &mut views)?
            {
                next = Some((target, value));
            }
        }
        Ok(())
    }

    fn read_shared_memory_view(
        &mut self,
        value: Value,
        target: TypeId,
        source: Site,
        views: &mut HashSet<(NonZeroU32, u64, TypeId)>,
    ) -> Result<Option<Value>> {
        let layout = self.image_read_layout(target, source, 0)?;
        if layout.size == 0 {
            return Ok(None);
        }
        let place = self.dereference_place(source, value)?;
        let extent = self.transfer_extent(place, target)?;
        let reinterpreted = place.byte_addressed
            || extent.union_field
            || !self.same_transfer_type(place.ty, target);
        if let Some(id) = extent.root {
            match self.products.location(id).root {
                LocationRoot::Static(index)
                    if !reinterpreted
                        || self.active.contains(&Key::Initializer(index as usize)) =>
                {
                    return Ok(None);
                }
                LocationRoot::ImportedStatic(_) if !reinterpreted => return Ok(None),
                _ => {}
            }
        }
        let backing = self.image_root_value(extent, place, source)?;
        // Typed storage has already checked its values. A raw view or a
        // byte update can make the selected pointee invalid for this type.
        if !reinterpreted && !matches!(backing, Value::Image(_) | Value::Unfilled) {
            return Ok(None);
        }
        self.check_transfer_lifetime(extent, source)?;
        self.check_transfer_range(extent, layout.size, source)?;
        // A decoded reborrow can have a fresh handle on every visit.
        if let Some(root) = extent.root
            && !views.insert((root, extent.offset, target))
        {
            return Ok(None);
        }
        self.decode_transfer_value(backing, extent, target, source)
            .map(Some)
    }

    fn decode_image_fields(
        &mut self,
        image: &Image,
        (offset, ty, variant): (usize, TypeId, Option<u32>),
        count: usize,
        source: Site,
        depth: usize,
    ) -> Result<Value> {
        if count > (64 * 1024 * 1024) / size_of::<Value>() {
            return Err(self
                .checker
                .error(source, "constant execution storage limit exceeded"));
        }
        let size = self.transfer_layout(ty)?.size;
        if size == 0 && count != 0 && matches!(self.checker.typed.types.get(ty), Shape::Array(..)) {
            let (child, _) = self.image_field(ty, variant, 0, source)?;
            let value = self.decode_image(image, offset, child, source, depth + 1)?;
            return Ok(self
                .products
                .storage(self.active.is_empty() && !self.retaining_promotion)
                .repeat(value, count as u64));
        }
        let mut values = Vec::with_capacity(count);
        for index in 0..count {
            let (child, base) = self.image_field(ty, variant, index, source)?;
            values.push(self.decode_image(image, offset + base, child, source, depth + 1)?);
        }
        Ok(self
            .products
            .storage(self.active.is_empty() && !self.retaining_promotion)
            .pack(variant, values.into_iter()))
    }

    pub(in crate::names::types::constants) fn same_provenance(
        &self,
        left: Value,
        right: Value,
    ) -> bool {
        if left == right {
            return true;
        }
        let symbolic = |value| match value {
            Value::Reference(id) => Some((id, 0, 0)),
            Value::Pointer(id) => {
                let pointer = self.products.pointer(id);
                match pointer.address {
                    PointerAddress::Referent(id) => Some((id, 0, pointer.metadata)),
                    PointerAddress::Subslice { referent, first } => {
                        Some((referent, first, pointer.metadata))
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(((left, first_left, meta_left), (right, first_right, meta_right))) =
            symbolic(left).zip(symbolic(right))
            && first_left == first_right
            && meta_left == meta_right
        {
            if left == right {
                return true;
            }
            let a = self.products.referent(left);
            let b = self.products.referent(right);
            a.origin.is_some() && a.origin == b.origin && a.writable == b.writable
        } else {
            false
        }
    }

    fn image_layout(&mut self, ty: TypeId, source: Site, depth: usize) -> Result<Layout> {
        if depth >= 128 {
            return Err(self
                .checker
                .error(source, "constant execution frame limit exceeded"));
        }
        self.transfer_layout(ty)
    }

    fn image_variant(&mut self, owner: u32, bits: u128, width: u32, source: Site) -> Result<u32> {
        let nominal = &self.checker.typed.aggregates.nominals[owner as usize];
        let selected = if nominal.explicit {
            if self
                .enum_image_tags
                .as_ref()
                .is_none_or(|tags| !tags.contains_key(&owner))
            {
                let variants = nominal.variants.clone();
                let mut tags = Vec::with_capacity(variants.len());
                let mask = u128::MAX >> (128 - width);
                for variant in variants {
                    tags.push((self.constant_discriminant(variant, source)? & mask, variant));
                }
                tags.sort_unstable();
                self.enum_image_tags
                    .get_or_insert_with(Box::default)
                    .insert(owner, tags.into_boxed_slice());
            }
            let tags = &self
                .enum_image_tags
                .as_ref()
                .ok_or(Missing("enum image tags"))?[&owner];
            tags.binary_search_by_key(&bits, |&(tag, _)| tag)
                .ok()
                .map(|index| tags[index].1)
        } else {
            u32::try_from(bits)
                .ok()
                .and_then(|ordinal| nominal.variants.start.checked_add(ordinal))
                .filter(|variant| nominal.variants.contains(variant))
        };
        selected.ok_or_else(|| {
            self.checker.error(
                source,
                "constant typed load has an invalid enum discriminant",
            )
        })
    }

    fn image_tag(
        &mut self,
        image: &mut Image,
        offset: usize,
        ty: TypeId,
        layout: Layout,
        variant: u32,
        source: Site,
    ) -> Result<()> {
        if let Some(niche) = self
            .memory_layout
            .as_ref()
            .ok_or(Missing("constant memory layout"))?
            .layouts
            .nullable
            .get(&ty)
        {
            let aggregates = &self.checker.typed.aggregates;
            let owner = aggregates.variants[variant as usize].owner;
            let first = aggregates.nominals[owner as usize].variants.start;
            let bytes = niche.carrier.bytes(&self.checker.typed.types);
            if let Some(bits) = niche.encoded(first, variant, u32::try_from(bytes * 8)?) {
                image.write_scalar(offset, bytes, bits);
            }
        } else if let Some(tag) = layout.tag {
            image.write_scalar(
                offset,
                (tag.width() / 8) as usize,
                self.constant_discriminant(variant, source)?,
            );
        }
        Ok(())
    }

    fn image_field(
        &self,
        ty: TypeId,
        variant: Option<u32>,
        index: usize,
        source: Site,
    ) -> Result<(TypeId, usize)> {
        let typed = &self.checker.typed;
        let layouts = &self
            .memory_layout
            .as_ref()
            .ok_or(Missing("constant memory layout"))?
            .layouts;
        let child = typed
            .constant_element_type(ty, variant, index)
            .ok_or_else(|| {
                self.checker
                    .error(source, "constant memory image requires a typed field")
            })?;
        let offset = match typed.types.get(ty) {
            Shape::Array(..) => {
                layouts.get(child).ok_or(Missing("computed layout"))?.size * index as u64
            }
            Shape::Tuple(..) => layouts.tuple_offset(ty, u32::try_from(index)?),
            Shape::Closure(_, _, _, environment) => {
                layouts.tuple_offset(environment, u32::try_from(index)?)
            }
            Shape::Aggregate(..) => layouts.field_offset(
                ty,
                typed.aggregates.variants[variant.ok_or(Missing("variant"))? as usize]
                    .fields
                    .start
                    + u32::try_from(index)?,
            ),
            _ => return Err(Missing("constant image field layout").into()),
        };
        Ok((child, usize::try_from(offset)?))
    }
}
