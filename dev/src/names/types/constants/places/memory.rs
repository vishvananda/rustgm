use super::super::super::layout::Layout;
use super::super::image::Image;
use super::{
    AggregateOp, ConstantPointer, Error, Evaluation, HashSet, InitializerKind, IntType, Key,
    Location, LocationRoot, Missing, NonZeroU32, Place, PointerAddress, Primitive, RawPlace,
    Result, Sequence, Shape, Site, StorageProjection, Task, TypeId, TypedCrate, Value, pop_value,
    products, store,
};
use crate::names::external::MemoryOp;

mod comparisons;
mod heap;
mod images;
mod offsets;
mod pointer_words;
mod simd;
mod slices;

#[derive(Clone, Copy)]
struct Extent {
    root: Option<NonZeroU32>,
    offset: u64,
    size: u64,
    align: u32,
    ty: TypeId,
    union_field: bool,
}

impl Extent {
    fn is_aligned(self, align: u32) -> bool {
        self.align >= align && self.offset.is_multiple_of(u64::from(align))
    }

    fn overlaps(self, other: Self, bytes: u64) -> bool {
        self.root.is_some() && self.root == other.root && self.offset.abs_diff(other.offset) < bytes
    }
}

impl Evaluation<'_, '_> {
    pub(in crate::names::types::constants) fn const_transmute(
        &mut self,
        item: TypeId,
        source: Site,
    ) -> Result<()> {
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function {
            parameters, result, ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        let input = types.lists.get(parameters)[0];
        if input == result {
            return Ok(());
        }
        if [input, result]
            .into_iter()
            .any(|ty| types.has_parameters(ty) || types.contains_projection(ty))
        {
            return Err(self.checker.error(
                source,
                "constant storage layout requires a closed normalized type",
            ));
        }
        let size = self.transfer_layout(input)?.size;
        let output = self.transfer_layout(result)?;
        if size != output.size {
            return Err(self.checker.error(
                source,
                "source transmute requires equal source and destination sizes",
            ));
        }
        let value = pop_value(&mut self.values)?;
        let image = self.image_with_value(size, value, input, source)?;
        let value = self.decode_image(&image, 0, result, source, 0)?;
        if output.references() {
            self.validate_memory_references(result, value, source)?;
        }
        self.values.push(value);
        Ok(())
    }

    pub(in crate::names::types::constants) fn transfer_layout(
        &mut self,
        ty: TypeId,
    ) -> Result<Layout> {
        if let Some(layout) = self
            .memory_layout
            .as_ref()
            .and_then(|work| work.layouts.get(ty))
        {
            return Ok(layout);
        }
        // A const call can demand storage before instance selection opens
        // the return type. Keep its identity and prepare the concrete fields
        // of this application, including its particular generic arguments.
        let storage = if let Shape::Opaque(id, ..) = self.checker.typed.types.get(ty) {
            if let Some(hidden) = self.checker.typed.types.revealed(ty) {
                hidden
            } else {
                let source = self
                    .checker
                    .typed
                    .opaque_returns
                    .as_ref()
                    .ok_or(Missing("opaque return table"))?
                    .get(id)
                    .source;
                self.reveal_const_storage(source, ty)?
            }
        } else {
            ty
        };
        let source = self.memory_use_site();
        match &mut self.checker {
            super::super::query::Access::Query(checker) => {
                checker.require_const_type_properties(storage)?;
                checker.prepare_storage_use(storage)?;
            }
            super::super::query::Access::Complete(checker) => {
                checker.prepare_storage_use(storage)?;
                if !checker.storage_use_prepared(storage) {
                    // A type first encountered behind a pointer can still have
                    // a field schema. A concrete transfer needs the selected
                    // fields, including those of a tuple or array component.
                    match checker.typed.types.get(storage) {
                        Shape::Aggregate(_, id, ..)
                            if checker.typed.aggregates.nominals[id as usize].projected_fields =>
                        {
                            checker.prepare_storage_fields(storage)?;
                        }
                        Shape::Tuple(_) | Shape::Array(..) if let Some(site) = source => {
                            checker.with_demanded_storage(|checker| {
                                checker.require_storage_properties(site, storage)
                            })?;
                        }
                        _ => {}
                    }
                }
            }
            super::super::query::Access::Read(_) => {}
        }
        let work = self.memory_layout.get_or_insert_with(Box::default);
        work.prepare_roots(&self.checker.typed, self.checker.graph, std::iter::once(ty))?;
        let Some(layout) = work.layouts.get(ty) else {
            return Err(Error::layout(
                u32::try_from(ty.index())?,
                "constant storage layout requires a closed sized type",
            )
            .into());
        };
        Ok(layout)
    }

    fn transfer_extent(&mut self, place: Place, ty: TypeId) -> Result<Extent> {
        let mut owner = place.ty.unwrap_or(ty);
        let mut offset = 0u64;
        if place.inline_index != u64::MAX {
            let Shape::Array(element, _) = self.checker.typed.types.get(owner) else {
                unreachable!();
            };
            offset = self.transfer_layout(element)?.size * place.inline_index;
        }
        let mut root = place.origin;
        let mut union_field = false;
        while let Some(id) = root {
            let location = self.products.location(id);
            let Some(projection) = location.projection else {
                break;
            };
            let parent = match projection {
                StorageProjection::Field(owner, _)
                | StorageProjection::Index(owner, _)
                | StorageProjection::ByteOffset(owner, _) => owner,
            };
            union_field |= self
                .checker
                .typed
                .aggregates
                .is_union(&self.checker.typed.types, parent);
            offset = offset.wrapping_add(match projection {
                StorageProjection::Field(_, AggregateOp::Field(field)) => {
                    self.transfer_layout(parent)?;
                    self.memory_layout
                        .as_ref()
                        .ok_or(Missing("constant memory layout"))?
                        .layouts
                        .field_offset(parent, field)
                }
                StorageProjection::Field(_, AggregateOp::TupleField(index)) => {
                    self.transfer_layout(parent)?;
                    self.memory_layout
                        .as_ref()
                        .ok_or(Missing("constant memory layout"))?
                        .layouts
                        .tuple_offset(parent, index)
                }
                StorageProjection::Index(_, index) => self.transfer_layout(owner)?.size * index,
                StorageProjection::ByteOffset(_, bytes) => bytes,
                StorageProjection::Field(..) => unreachable!(),
            });
            owner = parent;
            root = location.parent;
        }
        if !self.checker.typed.types.sized(owner)
            && let Some(array) = root.and_then(|root| self.text_backing_array(root, owner))
        {
            owner = array;
        }
        let layout = self.transfer_layout(owner)?;
        let heap = root.and_then(|id| {
            self.products
                .heap_allocation(self.products.location(id).root)
        });
        Ok(Extent {
            root,
            offset,
            size: heap.map_or(layout.size, |allocation| u64::from(allocation.size)),
            align: heap.map_or(layout.align(), |allocation| allocation.align),
            ty: owner,
            union_field,
        })
    }

    pub(in crate::names::types::constants) fn demand_image_value(
        &mut self,
        id: u32,
        ty: TypeId,
        site: Site,
    ) -> Result<Value> {
        self.decode_saved_image(id, 0, ty, self.memory_diagnostic_site(site))
    }

    pub(in crate::names::types::constants) fn constant_image_lane(
        &mut self,
        id: u32,
        offset: usize,
        ty: TypeId,
        replacement: Option<Value>,
        site: Site,
    ) -> Result<Value> {
        let Some(value) = replacement else {
            return self.decode_saved_image(id, offset, ty, site);
        };
        let (original, mut image) = self.products.take_image(id)?;
        let result = self.encode_image(&mut image, offset, value, ty, site, 0);
        let stored = self.products.save_image(
            original,
            image,
            self.active.is_empty() && !self.retaining_promotion,
        )?;
        result.map(|()| stored)
    }

    fn decode_saved_image(
        &mut self,
        id: u32,
        offset: usize,
        ty: TypeId,
        site: Site,
    ) -> Result<Value> {
        // The decoder can publish pointer and aggregate values. Keep the
        // image outside the arena during that work, then restore its handle.
        let image = self.products.detach_image(id)?;
        let result = self.decode_image(&image, offset, ty, site, 0);
        self.products.save_image(Some(id), image, false)?;
        result
    }

    pub(super) fn read_image_place(
        &mut self,
        id: u32,
        place: Place,
        source: Site,
    ) -> Result<Value> {
        let ty = self.byte_place_type(place)?;
        self.storage_projections.clear();
        let extent = self.transfer_extent(place, ty)?;
        self.decode_saved_image(id, usize::try_from(extent.offset)?, ty, source)
    }

    pub(super) fn write_image_place(
        &mut self,
        place: Place,
        value: Value,
        source: Site,
    ) -> Result<()> {
        self.storage_projections.clear();
        let ty = self.byte_place_type(place)?;
        let extent = self.transfer_extent(place, ty)?;
        let size = self.transfer_layout(ty)?.size;
        self.check_byte_range(extent, size, source)?;
        self.edit_image(extent, place, source, |eval, image, offset| {
            image.clear(offset, usize::try_from(size)?);
            eval.encode_image(image, offset, value, ty, source, 0)
        })
    }

    pub(super) fn store_byte_range(
        &mut self,
        view: super::SliceView,
        id: u32,
        source: Site,
    ) -> Result<()> {
        let backing = self.slice_backing_place(view);
        let ty = backing.ty.ok_or(Missing("byte range backing type"))?;
        let length = self
            .checker
            .typed
            .types
            .byte_array_length(ty)
            .ok_or(Missing("byte range backing array"))?;
        if view.first > length || view.length > length - view.first {
            return Err(self
                .checker
                .error(source, "constant subarray is out of bounds"));
        }
        let mut extent = self.transfer_extent(backing, ty)?;
        self.check_byte_range(extent, length, source)?;
        extent.offset += view.first;
        self.check_transfer_storage(backing, extent, view.length, source, true)?;
        let length = usize::try_from(view.length)?;
        // Snapshot before detaching the destination, even on a self-copy.
        let bytes = self
            .products
            .image(id)
            .byte_snapshot(0..length)
            .ok_or(Missing("initialized byte range"))?;
        self.edit_image(extent, backing, source, |_, image, offset| {
            image.copy_from(offset, &bytes, 0, length);
            Ok(())
        })
    }

    pub(super) fn memory_is_aligned(&mut self, place: Place, ty: TypeId) -> Result<bool> {
        let align = self.transfer_layout(ty)?.align();
        let extent = self.transfer_extent(place, ty)?;
        Ok(extent.is_aligned(align))
    }

    pub(super) fn check_raw_reference_extent(
        &mut self,
        place: Place,
        ty: TypeId,
        mutable: bool,
        source: Site,
    ) -> Result<()> {
        let layout = self.transfer_layout(ty)?;
        let extent = self.transfer_extent(place, ty)?;
        if !extent.is_aligned(layout.align()) {
            let message = if mutable {
                "constant raw mutable reference is unaligned"
            } else {
                "constant raw shared reference is unaligned"
            };
            return Err(self.checker.error(source, message));
        }
        if !layout.inhabited() {
            return Err(self
                .checker
                .error(source, "constant reference requires inhabited storage"));
        }
        self.check_byte_range(extent, layout.size, source)
    }

    fn check_byte_range(&self, extent: Extent, bytes: u64, source: Site) -> Result<()> {
        if extent.offset > extent.size || bytes > extent.size - extent.offset {
            return Err(self
                .checker
                .error(source, "constant byte access is outside allocation bounds"));
        }
        Ok(())
    }

    pub(in crate::names::types::constants) fn const_memory(
        &mut self,
        operation: MemoryOp,
        item: TypeId,
        source: Site,
    ) -> Result<()> {
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = types.get(signature) else {
            unreachable!()
        };
        let parameters = types.lists.get(parameters);
        let Shape::Pointer(_, ty) = types.get(parameters[0]) else {
            unreachable!()
        };
        let arity = parameters.len();
        let first = self.values.len() - arity;
        let pointer = self.values[first];
        let second = self.values.get(first + 1).copied();
        let count = self.values.get(first + 2).copied();
        self.values.truncate(first);
        if operation == MemoryOp::SwapNonoverlapping {
            return self.swap_nonoverlapping(
                source,
                ty,
                pointer,
                second.ok_or(Missing("second operand"))?,
            );
        }
        if let Some(count) = count {
            return self.counted_memory(
                operation,
                source,
                ty,
                pointer,
                second.ok_or(Missing("second operand"))?,
                u64::try_from(count.bits())?,
            );
        }
        self.scalar_memory(operation, source, ty, pointer, second)
    }

    pub(in crate::names::types::constants) fn simd_scalar_memory(
        &mut self,
        source: Site,
        ty: TypeId,
        pointer: Value,
        replacement: Option<Value>,
    ) -> Result<Value> {
        let floor = self.tasks.len();
        let operation = if replacement.is_some() {
            MemoryOp::Write
        } else {
            MemoryOp::Read
        };
        self.scalar_memory(operation, source, ty, pointer, replacement)?;
        self.evaluate_tasks_above(source, false, floor)
    }

    fn scalar_memory(
        &mut self,
        operation: MemoryOp,
        source: Site,
        ty: TypeId,
        pointer: Value,
        second: Option<Value>,
    ) -> Result<()> {
        let layout = self.transfer_layout(ty)?;
        let alignment_error = match operation {
            MemoryOp::Read => Some("constant raw pointer read is unaligned"),
            MemoryOp::Write => Some("constant raw pointer write is unaligned"),
            _ => None,
        };
        if layout.size == 0 {
            let (align, message) = alignment_error
                .map_or((1, "constant raw pointer is unaligned"), |message| {
                    (layout.align(), message)
                });
            self.check_pointer_alignment(pointer, ty, align, source, message)?;
            if second.is_some() {
                self.push_const_unit();
            } else {
                let value = self.decode_image(&Image::default(), 0, ty, source, 0)?;
                self.values.push(value);
            }
            return Ok(());
        }
        let mut place = self.dereference_place(source, pointer)?;
        place.materialize_index(&mut self.products, &self.checker.typed.types)?;
        let extent = self.transfer_extent(place, ty)?;
        self.check_transfer_storage(place, extent, layout.size, source, second.is_some())?;
        self.check_transfer_range(extent, layout.size, source)?;
        if !extent.is_aligned(layout.align())
            && let Some(message) = alignment_error
        {
            return Err(self.checker.error(source, message));
        }
        let matching = !place.byte_addressed && self.same_transfer_type(place.ty, ty);
        if let Some(value) = second {
            if matching {
                self.write_const_place(source, place, value)?;
            } else {
                self.edit_image(extent, place, source, |eval, image, offset| {
                    image.clear(offset, usize::try_from(layout.size)?);
                    eval.encode_image(image, offset, value, ty, source, 0)
                })?;
            }
            self.push_const_unit();
        } else if matching && !layout.references() {
            self.load_transfer(place, source);
        } else {
            let value = if matching {
                let floor = self.tasks.len();
                self.load_transfer(place, source);
                self.evaluate_tasks_above(source, false, floor)?
            } else {
                self.decode_transfer(place, extent, ty, source)?
            };
            if layout.references() {
                self.validate_memory_references(ty, value, source)?;
            }
            self.values.push(value);
        }
        Ok(())
    }

    fn check_transfer_lifetime(&self, extent: Extent, source: Site) -> Result<()> {
        if let Some(root) = extent.root {
            let location = self.products.location(root).root;
            if let LocationRoot::Local(slot) = location
                && self.live_local(root, slot).is_none()
            {
                return Err(self
                    .checker
                    .error(source, "constant pointer refers to expired storage"));
            }
            if self
                .products
                .heap_allocation(location)
                .is_some_and(|allocation| allocation.state == products::HeapState::Freed)
            {
                return Err(self
                    .checker
                    .error(source, "constant pointer refers to freed heap storage"));
            }
        }
        Ok(())
    }

    /// Shared storage permits a write inside an `UnsafeCell`. Check the full
    /// byte interval in the allocation, since a cast or pointer offset can
    /// leave the original field without changing the pointer's permission.
    fn in_cell_storage(&self, extent: Extent, bytes: u64) -> bool {
        let typed = &self.checker.typed;
        let Some(cell) = typed.aggregates.unsafe_cell else {
            return false;
        };
        let Some(memory) = &self.memory_layout else {
            return false;
        };
        let layouts = &memory.layouts;
        let mut ty = extent.ty;
        let mut offset = extent.offset;
        loop {
            let Some(layout) = layouts.get(ty) else {
                return false;
            };
            if offset >= layout.size || bytes > layout.size - offset {
                return false;
            }
            let count = match typed.types.get(ty) {
                Shape::Aggregate(def, ..) if def == cell => return true,
                Shape::Aggregate(_, id, ..) => {
                    let nominal = &typed.aggregates.nominals[id as usize];
                    if nominal.is_enum || nominal.is_union {
                        return false;
                    }
                    typed.aggregates.variants[nominal.variants.start as usize]
                        .fields
                        .len()
                }
                Shape::Tuple(list) => typed.types.lists.get(list).len(),
                Shape::Array(element, _) => {
                    let Some(stride) = layouts.get(element).map(|item| item.size) else {
                        return false;
                    };
                    if stride == 0 {
                        return false;
                    }
                    offset %= stride;
                    ty = element;
                    continue;
                }
                _ => return false,
            };
            let Some((field, relative)) = (0..count).find_map(|index| {
                use crate::names::types::{field_reflection::FieldIndex, layout::OffsetStep};
                let step = OffsetStep {
                    variant: 0,
                    field: u32::try_from(index).ok()?,
                };
                let (selection, field) = typed.aggregates.field_at(&typed.types, ty, step)?;
                let start = match selection {
                    FieldIndex::Nominal(index) => layouts.field_offset(ty, index),
                    FieldIndex::Tuple(index) => layouts.tuple_offset(ty, index),
                };
                let relative = offset.checked_sub(start)?;
                (relative < layouts.get(field)?.size).then_some((field, relative))
            }) else {
                return false;
            };
            ty = field;
            offset = relative;
        }
    }

    pub(super) fn raw_write_inside_cell(&mut self, place: Place) -> Result<bool> {
        if place.ty.is_none() || self.checker.typed.aggregates.unsafe_cell.is_none() {
            return Ok(false);
        }
        let ty = self.byte_place_type(place)?;
        let size = self.transfer_layout(ty)?.size;
        let extent = self.pointer_extent(place, ty)?;
        Ok(self.in_cell_storage(extent, size))
    }

    fn check_transfer_storage(
        &mut self,
        place: Place,
        extent: Extent,
        bytes: u64,
        source: Site,
        write: bool,
    ) -> Result<()> {
        self.check_transfer_lifetime(extent, source)?;
        let location = extent.root.map(|id| self.products.location(id));
        if write {
            if location
                .and_then(|location| self.products.heap_allocation(location.root))
                .is_some_and(|allocation| allocation.state.is_immutable())
            {
                return Err(self.checker.error(
                    source,
                    "constant execution cannot write frozen heap storage",
                ));
            }
            if location.is_some_and(|location| location.root.is_static()) {
                return Err(self
                    .checker
                    .error(source, "constant execution cannot write static storage"));
            }
            if !place.writable && !self.in_cell_storage(extent, bytes) {
                return Err(self.checker.error(
                    source,
                    "constant raw pointer write is derived from a shared reference",
                ));
            }
        } else if let Some(Location {
            root: LocationRoot::Static(index),
            ..
        }) = location
            && !self.static_reads
            && bytes != 0
        {
            let init = self.checker.typed.initializers[index as usize];
            if matches!(init.kind, InitializerKind::StaticMut) {
                return Err(self.checker.error(
                    source,
                    "constant execution cannot read mutable static storage",
                ));
            }
            if self.has_interior_mutability(extent.ty) {
                return Err(self.checker.error(
                    source,
                    "constant execution cannot read interior-mutable static storage",
                ));
            }
        }
        Ok(())
    }

    fn check_transfer_range(&self, extent: Extent, bytes: u64, source: Site) -> Result<()> {
        if bytes > extent.size.saturating_sub(extent.offset) {
            return Err(self.checker.error(
                source,
                "constant counted transfer exceeds allocation bounds",
            ));
        }
        Ok(())
    }

    fn load_transfer(&mut self, place: Place, source: Site) {
        self.tasks.extend([
            super::super::Task::Place(Task::Initialized(source)),
            super::super::Task::Place(Task::Load(place)),
        ]);
    }

    fn swap_nonoverlapping(
        &mut self,
        source: Site,
        ty: TypeId,
        left: Value,
        right: Value,
    ) -> Result<()> {
        let layout = self.transfer_layout(ty)?;
        if layout.size == 0 {
            const UNALIGNED: &str = "constant swap pointer is unaligned";
            self.check_pointer_alignment(left, ty, layout.align(), source, UNALIGNED)?;
            self.check_pointer_alignment(right, ty, layout.align(), source, UNALIGNED)?;
            self.push_const_unit();
            return Ok(());
        }
        let (left, a) = self.counted_place(left, ty, layout.align(), source)?;
        let (right, b) = self.counted_place(right, ty, layout.align(), source)?;
        for (place, extent) in [(left, a), (right, b)] {
            self.check_transfer_storage(place, extent, layout.size, source, true)?;
            self.check_transfer_range(extent, layout.size, source)?;
        }
        if a.overlaps(b, layout.size) {
            return Err(self
                .checker
                .error(source, "constant typed_swap_nonoverlapping regions overlap"));
        }
        let a_value = self.image_root_value(a, left, source)?;
        let b_value = if a.root.is_some() && a.root == b.root {
            a_value
        } else {
            self.image_root_value(b, right, source)?
        };
        let typed =
            [(left, a, a_value), (right, b, b_value)]
                .into_iter()
                .all(|(place, extent, value)| {
                    !place.byte_addressed
                        && !extent.union_field
                        && !matches!(value, Value::Image(_))
                        && self.same_transfer_type(place.ty, ty)
                });
        if typed {
            let floor = self.tasks.len();
            self.load_transfer(left, source);
            let a_value = self.evaluate_tasks_above(source, false, floor)?;
            self.load_transfer(right, source);
            let b_value = self.evaluate_tasks_above(source, false, floor)?;
            self.write_const_place(source, left, b_value)?;
            self.write_const_place(source, right, a_value)?;
        } else {
            self.swap_image_regions((a, a_value), (b, b_value), layout.size, source)?;
        }
        self.push_const_unit();
        Ok(())
    }

    pub(super) fn same_transfer_type(&self, actual: Option<TypeId>, requested: TypeId) -> bool {
        actual.is_some_and(|ty| self.checker.typed.types.same_transfer_type(ty, requested))
    }

    fn transfer_element(
        &mut self,
        mut place: Place,
        ty: TypeId,
        index: u64,
        source: Site,
    ) -> Result<Place> {
        if place.byte_addressed {
            return Err(self.checker.error(
                source,
                "constant byte projection requires layout-aware access",
            ));
        }
        if index == 0 {
            if !self.same_transfer_type(place.ty, ty) {
                return Err(self.checker.error(
                    source,
                    "constant counted transfer needs a matching storage type",
                ));
            }
            return Ok(place);
        }
        let location = self.products.location(place.origin.ok_or_else(|| {
            self.checker.error(
                source,
                "constant counted transfer exceeds allocation bounds",
            )
        })?);
        if let (Some(StorageProjection::Index(owner, first)), Some(parent)) =
            (location.projection, location.parent)
            && let Shape::Array(element, count) = self.checker.typed.types.get(owner)
            && self.same_transfer_type(Some(element), ty)
            && first + index < store::array_length(count)
        {
            if matches!(location.root, LocationRoot::Local(_)) {
                place.origin = Some(parent);
                place.ty = Some(owner);
                place.inline_index = first + index;
            } else {
                place.origin = Some(
                    self.products
                        .location_child(parent, StorageProjection::Index(owner, first + index)),
                );
            }
            return Ok(place);
        }
        Err(self.checker.error(
            source,
            "constant counted transfer needs contiguous elements of the selected type",
        ))
    }

    fn check_pointer_alignment(
        &mut self,
        pointer: Value,
        ty: TypeId,
        align: u32,
        source: Site,
        message: &'static str,
    ) -> Result<()> {
        let aligned = if let Value::Pointer(id) = pointer
            && let PointerAddress::Absolute(address) = self.products.pointer(id).address
        {
            address.is_multiple_of(u64::from(align))
        } else {
            let place = self.dereference_place(source, pointer)?;
            self.transfer_extent(place, ty)?.is_aligned(align)
        };
        if aligned {
            Ok(())
        } else {
            Err(self.checker.error(source, message))
        }
    }

    fn counted_memory(
        &mut self,
        operation: MemoryOp,
        source: Site,
        ty: TypeId,
        pointer: Value,
        other: Value,
        count: u64,
    ) -> Result<()> {
        let layout = self.transfer_layout(ty)?;
        let fill = operation == MemoryOp::WriteBytes;
        let bytes = layout
            .size
            .checked_mul(count)
            .filter(|&bytes| i64::try_from(bytes).is_ok())
            .ok_or_else(|| {
                let message = if fill {
                    "constant fill byte count exceeds allocation size"
                } else {
                    "constant copy byte count exceeds allocation size"
                };
                self.checker.error(source, message)
            })?;
        if bytes == 0 {
            if !fill {
                const UNALIGNED: &str = "constant counted pointer is unaligned";
                let align = layout.align();
                self.check_pointer_alignment(pointer, ty, align, source, UNALIGNED)?;
                self.check_pointer_alignment(other, ty, align, source, UNALIGNED)?;
            }
            self.push_const_unit();
            return Ok(());
        }
        // A fill writes only bytes. A counted copy keeps the selected
        // element alignment for both pointers.
        let align = if fill { 1 } else { layout.align() };
        let (first, first_extent) = self.counted_place(pointer, ty, align, source)?;
        let second = if fill {
            None
        } else {
            Some(self.counted_place(other, ty, align, source)?)
        };
        self.check_transfer_range(first_extent, bytes, source)?;
        if let Some((target, target_extent)) = second {
            self.check_transfer_range(target_extent, bytes, source)?;
            let overlap = first_extent.overlaps(target_extent, bytes);
            if operation == MemoryOp::CopyNonoverlapping && overlap {
                return Err(self
                    .checker
                    .error(source, "constant copy_nonoverlapping regions overlap"));
            }
            self.check_transfer_storage(first, first_extent, bytes, source, false)?;
            self.check_transfer_storage(target, target_extent, bytes, source, true)?;
            let backwards = overlap && target_extent.offset > first_extent.offset;
            let typed_span = !first_extent.union_field
                && !target_extent.union_field
                && self.transfer_element(first, ty, count - 1, source).is_ok()
                && self.transfer_element(target, ty, count - 1, source).is_ok()
                && !matches!(
                    self.image_root_value(first_extent, first, source)?,
                    Value::Image(_)
                )
                && !matches!(
                    self.image_root_value(target_extent, target, source)?,
                    Value::Image(_)
                );
            if typed_span {
                self.transfer_elements(first, target, ty, count, backwards, source)?;
            } else {
                self.copy_image_region(
                    (first_extent, first),
                    (target_extent, target),
                    bytes,
                    source,
                )?;
            }
        } else {
            self.check_transfer_storage(first, first_extent, bytes, source, true)?;
            let byte = u8::try_from(other.bits())?;
            if matches!(
                self.checker.typed.types.get(ty),
                Shape::Primitive(Primitive::Integer(_))
            ) && !first_extent.union_field
                && self.transfer_element(first, ty, count - 1, source).is_ok()
                && !matches!(
                    self.image_root_value(first_extent, first, source)?,
                    Value::Image(_)
                )
            {
                let value =
                    u128::from_le_bytes([byte; 16]) >> (128 - u32::try_from(layout.size)? * 8);
                for index in 0..count {
                    let target = self.transfer_element(first, ty, index, source)?;
                    self.write_const_place(source, target, Value::scalar(value))?;
                }
            } else {
                self.edit_image(first_extent, first, source, |_, image, offset| {
                    image.fill(offset, usize::try_from(bytes)?, byte);
                    Ok(())
                })?;
            }
        }
        self.push_const_unit();
        Ok(())
    }

    fn counted_place(
        &mut self,
        pointer: Value,
        ty: TypeId,
        align: u32,
        source: Site,
    ) -> Result<(Place, Extent)> {
        if let Value::Pointer(id) = pointer
            && matches!(
                self.products.pointer(id).address,
                PointerAddress::Absolute(_)
            )
        {
            return Err(self.checker.error(
                source,
                "constant counted memory access has no allocation provenance",
            ));
        }
        let mut place = self.dereference_place(source, pointer)?;
        place.materialize_index(&mut self.products, &self.checker.typed.types)?;
        let extent = self.transfer_extent(place, ty)?;
        if !extent.is_aligned(align) {
            return Err(self
                .checker
                .error(source, "constant counted pointer is unaligned"));
        }
        Ok((place, extent))
    }

    fn transfer_elements(
        &mut self,
        first: Place,
        target: Place,
        ty: TypeId,
        count: u64,
        backwards: bool,
        source: Site,
    ) -> Result<()> {
        let floor = self.tasks.len();
        for offset in 0..count {
            let index = if backwards {
                count - 1 - offset
            } else {
                offset
            };
            let from = self.transfer_element(first, ty, index, source)?;
            let to = self.transfer_element(target, ty, index, source)?;
            self.tasks.push(super::super::Task::Place(Task::Load(from)));
            let value = self.evaluate_tasks_above(source, false, floor)?;
            self.write_const_place(source, to, value)?;
        }
        Ok(())
    }
}

impl Evaluation<'_, '_> {
    pub(in crate::names::types::constants) fn has_interior_mutability(
        &mut self,
        ty: TypeId,
    ) -> bool {
        let typed = &self.checker.typed;
        typed.aggregates.has_interior_mutability_marker()
            && self
                .interior_mutability
                .get_or_insert_with(Box::default)
                .contains(&typed.types, &typed.aggregates, ty)
    }

    /// Whether the concrete constant `value` of type `ty` actively contains an
    /// `UnsafeCell` or atomic value (for example `None: Option<Cell<u8>>` is
    /// frozen, while `Some(Cell::new(0))` is interior-mutable).
    pub(in crate::names::types::constants) fn value_has_interior_mutability(
        &mut self,
        ty: TypeId,
        value: Value,
    ) -> bool {
        if !self.has_interior_mutability(ty) {
            return false;
        }
        let mut pending = vec![(ty, value)];
        let mut seen = HashSet::default();
        while let Some((ty, value)) = pending.pop() {
            let ty = self.checker.typed.types.revealed(ty).unwrap_or(ty);
            if !self.has_interior_mutability(ty) || !seen.insert((ty, value)) {
                continue;
            }
            let typed = &self.checker.typed;
            if matches!(
                typed.types.get(ty),
                Shape::Aggregate(def, nominal, ..)
                    if typed.aggregates.unsafe_cell == Some(def)
                        || typed
                            .aggregates
                            .atomic_nominal
                            .is_some_and(|atomic| nominal + 1 == atomic.get())
            ) {
                return true;
            }
            match value {
                Value::Variant(_)
                | Value::Scalar(_)
                | Value::Constructor(..)
                | Value::Function(_)
                | Value::SpecializedFunction(_)
                | Value::Reference(_)
                | Value::Pointer(_)
                | Value::Text(_) => {}
                Value::Product(id) => {
                    let (variant, fields) = self.products.product(id);
                    match fields {
                        super::super::Sequence::Fields(fields) => {
                            pending.extend(fields.iter().enumerate().filter_map(
                                |(index, &field)| {
                                    self.checker
                                        .typed
                                        .constant_element_type(ty, variant, index)
                                        .map(|child| (child, field))
                                },
                            ));
                        }
                        super::super::Sequence::Repeat(element, length) if length != 0 => {
                            if let Some(child) =
                                self.checker.typed.constant_element_type(ty, variant, 0)
                            {
                                pending.push((child, element));
                            }
                        }
                        super::super::Sequence::Repeat(..) => {}
                        super::super::Sequence::Union(..) => return true,
                    }
                }
                Value::Image(_) | Value::Unfilled => return true,
            }
        }
        false
    }
}
