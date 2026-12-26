use super::super::aggregates::Aggregates;
use super::super::patterns::{Edges, Field, Kind, Member, PatternId};
use super::super::store::array_length;
use super::{
    AggregateOp, Checker, Children, ConstantPointer, DefId, Evaluation, HashMap, HashSet, Key,
    LocationRoot, Missing, NonZeroU32, Operation, PointerAddress, Primitive, Result, Shape, Site,
    StorageProjection, Syntax, TypeId, TypedCrate, Types, Value, places, pop_value, ranks,
};
use crate::names::types::FactResult;
use crate::source::output_index;

#[derive(Clone, Copy)]
enum Product {
    Fields {
        variant: Option<u32>,
        fields: Edges,
    },
    Repeat {
        element: Value,
        length: u64,
    },
    Union {
        variant: u32,
        field: u32,
        value: Value,
    },
}

#[cfg(test)]
const _: () = assert!(size_of::<Product>() == 32);

pub(super) struct Products {
    constant: Storage,
    storage_limit: usize,
    promotion: Storage,
    static_roots: HashMap<LocationRoot, NonZeroU32>,
    local_fields: HashMap<(NonZeroU32, TypeId, AggregateOp), NonZeroU32>,
    writable: HashSet<u32>,
    pub(super) imported: HashMap<DefId, Value>,
    // Compact scalar writes keep just the field and bits. Preserve the
    // checked size, including tail padding, for the constants view.
    pub(super) union_sizes: HashMap<TypeId, usize>,
}

// Promotion results are discarded after qualification. A temporary product
// can contain cached constants, so each handle identifies its own storage.
const TEMPORARY: u32 = 1 << 31;

#[derive(Default)]
pub(in crate::names::types) struct Storage {
    nodes: Vec<Product>,
    unit: Option<Value>,
    fields: Vec<Value>,
    images: crate::on_demand::OnDemand<Images>,
    heap: Option<Box<HashMap<u32, HeapAllocation>>>,
    pub(super) reflection: Option<Box<ReflectionValues>>,
    referents: Vec<places::Place>,
    pointers: Vec<ConstantPointer>,
    locations: Vec<places::Location>,
    text: super::super::patterns::Text,
    tag: u32,
}

#[derive(Default)]
pub(super) struct ReflectionValues {
    pub(super) types: HashMap<(TypeId, TypeId), Value>,
    pub(super) tables: HashMap<(TypeId, TypeId, TypeId), Value>,
    pub(super) descriptions: HashMap<(TypeId, TypeId), Value>,
    pub(super) names: HashMap<TypeId, Value>,
}

#[derive(Clone, Copy)]
pub(super) struct HeapAllocation {
    pub(super) size: u32,
    pub(super) align: u32,
    pub(super) state: HeapState,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum HeapState {
    Live,
    Global,
    Published,
    Freed,
}

impl HeapState {
    pub(super) fn is_immutable(self) -> bool {
        matches!(self, Self::Global | Self::Published)
    }
}

#[derive(Default)]
struct Images {
    entries: Vec<super::image::Image>,
    payload_bytes: usize,
}

impl Default for Products {
    fn default() -> Self {
        Self {
            constant: Storage::default(),
            storage_limit: 64 * 1024 * 1024,
            promotion: Storage {
                tag: TEMPORARY,
                ..Storage::default()
            },
            static_roots: HashMap::default(),
            local_fields: HashMap::default(),
            writable: HashSet::default(),
            imported: HashMap::default(),
            union_sizes: HashMap::default(),
        }
    }
}

pub(super) enum Task {
    Pack {
        start: usize,
        call: bool,
    },
    Record {
        variant: u32,
        start: usize,
        fields: usize,
        update: bool,
    },
    Variant(u32, usize),
    Repeat(u64),
}

impl TypedCrate {
    pub(in crate::names::types) fn constant_element_type(
        &self,
        ty: TypeId,
        variant: Option<u32>,
        index: usize,
    ) -> Option<TypeId> {
        let ty = self
            .types
            .storage_base(self.types.revealed(ty).unwrap_or(ty));
        let ty = match self.types.get(ty) {
            Shape::Closure(_, _, _, env) => env,
            _ => ty,
        };
        match self.types.get(ty) {
            Shape::Array(element, _) => Some(element),
            Shape::Tuple(fields) => self.types.lists.get(fields).get(index).copied(),
            Shape::Aggregate(..) => {
                let variant = self.aggregates.variants.get(variant? as usize)?;
                let field = variant.fields.clone().nth(index)?;
                Some(self.aggregates.field_type(ty, field))
            }
            _ => None,
        }
    }
}

impl Storage {
    // The top bit selects the owning store and cannot be part of the index.
    fn tagged_index(&self, position: usize) -> u32 {
        let index = crate::arena_index::offset(position);
        assert!(index < TEMPORARY, "constant storage exhausted");
        index | self.tag
    }

    fn push_image(&mut self, image: super::image::Image) -> FactResult<Value> {
        let images = self.images.ensure();
        let id = output_index(images.entries.len())? | self.tag;
        images.payload_bytes += image.storage_bytes();
        images.entries.push(image);
        Ok(Value::Image(id))
    }

    pub(in crate::names::types) fn restore_heap(
        &mut self,
        id: u32,
        align: u32,
        image: super::image::Image,
    ) -> FactResult<()> {
        let size = output_index(image.len())?;
        let value = self.push_image(image)?;
        let id = id & !TEMPORARY;
        self.referents[id as usize].value = value;
        self.heap.get_or_insert_with(Box::default).insert(
            id,
            HeapAllocation {
                size,
                align,
                state: HeapState::Published,
            },
        );
        Ok(())
    }

    fn push(&mut self, product: Product) -> Value {
        let index = self.tagged_index(self.nodes.len());
        self.nodes.push(product);
        Value::Product(index)
    }

    pub(in crate::names::types) fn pack(
        &mut self,
        variant: Option<u32>,
        fields: impl Iterator<Item = Value>,
    ) -> Value {
        let first = self.fields.len();
        self.fields.extend(fields);
        if first == self.fields.len() {
            return variant.map_or_else(|| self.unit(), Value::Variant);
        }
        self.push(Product::Fields {
            variant,
            fields: Edges::new(first, self.fields.len()),
        })
    }

    pub(in crate::names::types) fn repeat(&mut self, element: Value, length: u64) -> Value {
        self.push(Product::Repeat { element, length })
    }

    pub(in crate::names::types) fn union(
        &mut self,
        variant: u32,
        field: u32,
        value: Value,
    ) -> Value {
        self.push(Product::Union {
            variant,
            field,
            value,
        })
    }

    pub(super) fn unit(&mut self) -> Value {
        if let Some(value) = self.unit {
            return value;
        }
        let value = self.push(Product::Fields {
            variant: None,
            fields: Edges::new(self.fields.len(), self.fields.len()),
        });
        self.unit = Some(value);
        value
    }

    pub(super) fn reference(&mut self, place: places::Place) -> Value {
        let id = self.tagged_index(self.referents.len());
        self.referents.push(place);
        Value::Reference(id)
    }

    pub(in crate::names::types) fn owned_reference(&mut self, ty: TypeId, value: Value) -> Value {
        let mut place = places::Place::owned(value);
        place.ty = Some(ty);
        self.reference(place)
    }

    pub(in crate::names::types) fn projected_reference(
        &mut self,
        root: LocationRoot,
        ty: TypeId,
        projections: impl IntoIterator<Item = StorageProjection>,
    ) -> Value {
        let mut location = self.location(places::Location {
            root,
            parent: None,
            projection: None,
        });
        let mut place = places::Place::owned(Value::Unfilled);
        for projection in projections {
            place.byte_addressed |= matches!(projection, StorageProjection::ByteOffset(..));
            location = self.location(places::Location {
                root,
                parent: Some(location),
                projection: Some(projection),
            });
        }
        place.origin = Some(location);
        place.ty = Some(ty);
        self.reference(place)
    }

    pub(in crate::names::types) fn pointer(&mut self, value: ConstantPointer) -> Value {
        let id = self.tagged_index(self.pointers.len());
        self.pointers.push(value);
        Value::Pointer(id)
    }

    fn location(&mut self, place: places::Location) -> NonZeroU32 {
        let slot = crate::arena_index::slot(self.locations.len());
        assert!(slot.get() < TEMPORARY, "constant locations exhausted");
        self.locations.push(place);
        slot | self.tag
    }

    pub(in crate::names::types) fn text_literal(
        &mut self,
        bytes: &[u8],
        ty: Option<TypeId>,
    ) -> Value {
        let mut place = places::Place::owned(self.text_value(bytes));
        place.ty = ty;
        self.reference(place)
    }

    pub(in crate::names::types) fn text_value(&mut self, bytes: &[u8]) -> Value {
        let id = if self.tag == 0 {
            self.text.intern(bytes)
        } else {
            self.text.push(bytes)
        };
        Value::Text(id | self.tag)
    }
}

impl Products {
    pub(super) fn static_root(&mut self, root: LocationRoot) -> NonZeroU32 {
        *self.static_roots.entry(root).or_insert_with(|| {
            self.constant.location(places::Location {
                root,
                parent: None,
                projection: None,
            })
        })
    }

    pub(super) fn local_root(&mut self, slot: u32) -> NonZeroU32 {
        self.promotion.location(places::Location {
            root: LocationRoot::Local(slot),
            parent: None,
            projection: None,
        })
    }

    pub(super) fn referent_root(&mut self, id: u32) -> NonZeroU32 {
        self.storage(id & TEMPORARY != 0)
            .location(places::Location {
                root: LocationRoot::Referent(id),
                parent: None,
                projection: None,
            })
    }

    pub(super) fn location_child(
        &mut self,
        parent: NonZeroU32,
        projection: places::StorageProjection,
    ) -> NonZeroU32 {
        let base = self.location(parent);
        let location = places::Location {
            root: base.root,
            parent: Some(parent),
            projection: Some(projection),
        };
        if let StorageProjection::Field(ty, field) = projection
            && matches!(base.root, LocationRoot::Local(_))
            && base.parent.is_none()
        {
            // The root distinguishes binding lifetimes even when a frame slot
            // is reused. Index-driven paths can be different on every access.
            return *self
                .local_fields
                .entry((parent, ty, field))
                .or_insert_with(|| self.promotion.location(location));
        }
        self.storage(parent.get() & TEMPORARY != 0)
            .location(location)
    }

    pub(super) fn location(&self, id: NonZeroU32) -> places::Location {
        let (storage, index) = self.lookup(id.get() - 1);
        storage.locations[index]
    }

    pub(super) fn storage(&mut self, promotion: bool) -> &mut Storage {
        if promotion {
            &mut self.promotion
        } else {
            &mut self.constant
        }
    }

    pub(super) fn storage_limit(&self) -> usize {
        self.storage_limit
    }

    // Materializing a published graph and deriving one updated record from
    // it require storage proportional to its distinct nodes and field edges.
    // The graph is charged once, on a cache miss. Repeated uses, including
    // expansions of a repeated element, grant no further storage.
    pub(super) fn admit_graph(&mut self, nodes: usize, fields: usize) {
        let node = size_of::<Product>();
        let bytes = nodes
            .saturating_mul(node)
            .saturating_add(fields.saturating_mul(size_of::<Value>()));
        self.storage_limit = self.storage_limit.saturating_add(bytes.saturating_mul(2));
    }

    pub(super) fn location_mark(&self) -> (usize, usize) {
        (
            self.promotion.locations.len(),
            self.constant.referents.len(),
        )
    }

    pub(super) fn retire_locations(&mut self, (first, refs): (usize, usize)) {
        if self.promotion.locations.len() == first {
            return;
        }
        // All frames of the root initializer have returned. Locations point
        // only to earlier parents, so keep the prefix through the last
        // address still recorded by a permanent referent.
        let retained = self.constant.referents[refs..]
            .iter()
            .filter_map(|place| {
                let origin = place.origin?.get();
                (origin & TEMPORARY != 0).then_some((origin & !TEMPORARY) as usize)
            })
            .max()
            .unwrap_or(0);
        self.promotion.locations.truncate(first.max(retained));
        if self.local_fields.capacity() > 256
            && self.local_fields.len() < self.local_fields.capacity() / 8
        {
            self.local_fields = HashMap::default();
        } else {
            self.local_fields.clear();
        }
    }

    pub(super) fn storage_bytes(&self) -> usize {
        fn bytes(storage: &Storage) -> usize {
            storage.nodes.len() * size_of::<Product>()
                + storage.fields.len() * size_of::<Value>()
                + storage.referents.len() * size_of::<places::Place>()
                + storage.pointers.len() * size_of::<ConstantPointer>()
                + storage.locations.len() * size_of::<places::Location>()
                + storage.heap.as_ref().map_or(0, |heap| {
                    heap.capacity() * size_of::<(u32, HeapAllocation)>()
                })
                + storage.reflection.as_ref().map_or(0, |work| {
                    work.types.capacity() * size_of::<((TypeId, TypeId), Value)>()
                        + work.tables.capacity() * size_of::<((TypeId, TypeId, TypeId), Value)>()
                        + work.descriptions.capacity() * size_of::<((TypeId, TypeId), Value)>()
                        + work.names.capacity() * size_of::<(TypeId, Value)>()
                })
                + storage.images.get().map_or(0, |images| {
                    images.entries.capacity() * size_of::<super::image::Image>()
                        + images.payload_bytes
                })
        }
        bytes(&self.constant)
            + bytes(&self.promotion)
            + self.union_sizes.capacity() * size_of::<(TypeId, usize)>()
            + self.local_fields.len() * size_of::<((NonZeroU32, TypeId, AggregateOp), NonZeroU32)>()
    }

    pub(super) fn clear_promotion(&mut self) {
        self.writable.retain(|id| id & TEMPORARY == 0);
        self.local_fields.clear();
        self.promotion.nodes.clear();
        self.promotion.images = crate::on_demand::OnDemand::default();
        self.promotion.heap = None;
        if let Some(reflection) = &mut self.promotion.reflection {
            reflection.types.clear();
            reflection.tables.clear();
            reflection.descriptions.clear();
            reflection.names.clear();
        }
        self.promotion.unit = None;
        self.promotion.fields.clear();
        self.promotion.referents.clear();
        self.promotion.pointers.clear();
        let retained = self
            .constant
            .referents
            .iter()
            .filter_map(|place| {
                let origin = place.origin?.get();
                (origin & TEMPORARY != 0).then_some((origin & !TEMPORARY) as usize)
            })
            .max()
            .unwrap_or(0);
        self.promotion.locations.truncate(retained);
        self.promotion.text.clear();
    }

    fn lookup(&self, id: u32) -> (&Storage, usize) {
        let storage = if id & TEMPORARY == 0 {
            &self.constant
        } else {
            &self.promotion
        };
        (storage, (id & !TEMPORARY) as usize)
    }

    pub(super) fn element(&self, value: Value, index: u64) -> Option<Value> {
        match value {
            Value::Text(id) => self
                .text(id)
                .get(usize::try_from(index).ok()?)
                .map(|&byte| Value::scalar(byte.into())),
            Value::Product(id) => {
                let (storage, id) = self.lookup(id);
                match storage.nodes[id] {
                    Product::Fields { fields, .. } => fields
                        .indices()
                        .nth(index.try_into().ok()?)
                        .map(|index| storage.fields[index]),
                    Product::Repeat { element, length } => (index < length).then_some(element),
                    Product::Union { .. } => None,
                }
            }
            _ => None,
        }
    }

    // The field vector also contains unrelated completed initializers.
    // Bound an individual expansion and the bytes it would retain, without
    // charging earlier products against the per-expansion field limit.
    fn can_expand(&self, first: usize, count: usize) -> bool {
        const FIELDS: usize = 1_048_576;
        count <= FIELDS
            && (first <= FIELDS - count
                || self.storage_bytes() + count * size_of::<Value>() <= self.storage_limit)
    }

    pub(super) fn copy_array_range(
        &mut self,
        value: Value,
        first: u64,
        len: u64,
        temporary: bool,
    ) -> Option<Value> {
        let last = first.checked_add(len)?;
        if let Value::Text(id) = value {
            let first = usize::try_from(first).ok()?;
            let last = usize::try_from(last).ok()?;
            if last > self.text(id).len() {
                return None;
            }
            let start = self.storage(temporary).fields.len();
            if !self.can_expand(start, last - first) {
                return None;
            }
            for index in first..last {
                let byte = self.text(id)[index];
                self.storage(temporary)
                    .fields
                    .push(Value::scalar(byte.into()));
            }
            let storage = self.storage(temporary);
            return Some(storage.push(Product::Fields {
                variant: None,
                fields: Edges::new(start, storage.fields.len()),
            }));
        }
        let Value::Product(id) = value else {
            return None;
        };
        let (source, index) = self.lookup(id);
        match source.nodes[index] {
            Product::Repeat { element, length } if last <= length => {
                self.share(element);
                Some(self.storage(temporary).repeat(element, len))
            }
            Product::Fields {
                variant: None,
                fields,
            } if last <= fields.indices().len() as u64 => {
                let base = fields.indices().start;
                let first = usize::try_from(first).ok()?;
                let last = usize::try_from(last).ok()?;
                let start = self.storage(temporary).fields.len();
                if !self.can_expand(start, last - first) {
                    return None;
                }
                for index in base + first..base + last {
                    let field = self.lookup(id).0.fields[index];
                    self.share(field);
                    self.storage(temporary).fields.push(field);
                }
                let storage = self.storage(temporary);
                Some(storage.push(Product::Fields {
                    variant: None,
                    fields: Edges::new(start, storage.fields.len()),
                }))
            }
            _ => None,
        }
    }

    pub(super) fn share(&mut self, value: Value) {
        if let Value::Product(id) = value {
            self.writable.remove(&id);
        } else if let Value::Image(id) = value {
            self.storage(id & TEMPORARY != 0)
                .images
                .indexed_mut()
                .entries[(id & !TEMPORARY) as usize]
                .shared = true;
        }
    }

    pub(super) fn image(&self, id: u32) -> &super::image::Image {
        let storage = if id & TEMPORARY != 0 {
            &self.promotion
        } else {
            &self.constant
        };
        &storage.images.indexed().entries[(id & !TEMPORARY) as usize]
    }

    pub(super) fn take_image(&mut self, id: u32) -> FactResult<(Option<u32>, super::image::Image)> {
        let image = self.image(id);
        Ok(if image.shared {
            let mut copy = image.clone();
            copy.shared = false;
            (None, copy)
        } else {
            (Some(id), self.detach_image(id)?)
        })
    }

    pub(super) fn detach_image(&mut self, id: u32) -> FactResult<super::image::Image> {
        let images = self
            .storage(id & TEMPORARY != 0)
            .images
            .get_mut()
            .ok_or(Missing("constant image storage"))?;
        let image = std::mem::take(&mut images.entries[(id & !TEMPORARY) as usize]);
        images.payload_bytes -= image.storage_bytes();
        Ok(image)
    }

    pub(super) fn save_image(
        &mut self,
        id: Option<u32>,
        image: super::image::Image,
        temporary: bool,
    ) -> FactResult<Value> {
        Ok(if let Some(id) = id {
            let images = self
                .storage(id & TEMPORARY != 0)
                .images
                .get_mut()
                .ok_or(Missing("constant image storage"))?;
            images.payload_bytes += image.storage_bytes();
            images.entries[(id & !TEMPORARY) as usize] = image;
            Value::Image(id)
        } else {
            self.storage(temporary).push_image(image)?
        })
    }

    fn replace_union(&mut self, id: &mut u32, product: Product) {
        if self.writable.contains(id) {
            self.storage(*id & TEMPORARY != 0).nodes[(*id & !TEMPORARY) as usize] = product;
        } else {
            if let Product::Union { value, .. } = product {
                self.share(value);
            }
            let Value::Product(copy) = self.storage(*id & TEMPORARY != 0).push(product) else {
                unreachable!()
            };
            *id = copy;
            self.writable.insert(copy);
        }
    }

    pub(super) fn read_union_field(
        &self,
        typed: &TypedCrate,
        owner: TypeId,
        target: u32,
        value: Value,
    ) -> std::result::Result<Option<Value>, &'static str> {
        let Value::Product(id) = value else {
            return Ok(Some(Value::Unfilled));
        };
        let (storage, id) = self.lookup(id);
        let Product::Union { field, value, .. } = storage.nodes[id] else {
            unreachable!()
        };
        let shape = |field| typed.types.get(typed.aggregates.field_type(owner, field));
        let (Shape::Primitive(target_type), Value::Scalar(_)) = (shape(target), value) else {
            if field == target {
                return Ok(Some(value));
            }
            return Ok(None);
        };
        let to = super::super::layout::primitive_size(target_type);
        if field != target {
            let Shape::Primitive(source) = shape(field) else {
                return Ok(None);
            };
            if super::super::layout::primitive_size(source) < to {
                return Err("constant union scalar read uses uninitialized bytes");
            }
        }
        let bits = value.bits() & (u128::MAX >> (128 - to * 8));
        match target_type {
            Primitive::Bool if bits > 1 => {
                Err("constant union scalar read has invalid bool representation")
            }
            Primitive::Char if u32::try_from(bits).ok().and_then(char::from_u32).is_none() => {
                Err("constant union scalar read has invalid char representation")
            }
            _ => Ok(Some(Value::scalar(bits))),
        }
    }

    pub(super) fn write_union_field(
        &mut self,
        typed: &TypedCrate,
        owner: TypeId,
        target: u32,
        current: Value,
        replacement: Value,
    ) -> Option<Value> {
        let Value::Product(mut id) = current else {
            return None;
        };
        let (storage, slot) = self.lookup(id);
        let Product::Union {
            variant,
            field,
            value,
        } = storage.nodes[slot]
        else {
            return None;
        };
        let mut stored = Product::Union {
            variant,
            field: target,
            value: replacement,
        };
        if field != target && matches!((value, replacement), (Value::Scalar(_), Value::Scalar(_))) {
            let shape = |field| typed.types.get(typed.aggregates.field_type(owner, field));
            if let (Shape::Primitive(from), Shape::Primitive(to)) = (shape(field), shape(target)) {
                let to = super::super::layout::primitive_size(to);
                if to < super::super::layout::primitive_size(from) {
                    let mask = u128::MAX >> (128 - to * 8);
                    stored = Product::Union {
                        variant,
                        field,
                        value: Value::scalar((value.bits() & !mask) | (replacement.bits() & mask)),
                    };
                }
            }
        }
        self.replace_union(&mut id, stored);
        Some(Value::Product(id))
    }

    pub(super) fn writable_field(
        &mut self,
        aggregates: &Aggregates,
        value: Value,
        projection: StorageProjection,
    ) -> Option<(u32, usize)> {
        if let Value::Text(text) = value {
            let StorageProjection::Index(_, index) = projection else {
                return None;
            };
            let length = self.text(text).len() as u64;
            if index >= length {
                return None;
            }
            let Value::Product(id) =
                self.copy_array_range(value, 0, length, text & TEMPORARY != 0)?
            else {
                unreachable!();
            };
            self.writable.insert(id);
            return Some((id, usize::try_from(index).ok()?));
        }
        let Value::Product(mut id) = value else {
            return None;
        };
        let (storage, slot) = self.lookup(id);
        if let Product::Union { field, .. } = storage.nodes[slot] {
            if !matches!(projection, StorageProjection::Field(_, AggregateOp::Field(target)) if target == field)
            {
                return None;
            }
            if !self.writable.contains(&id) {
                self.replace_union(&mut id, storage.nodes[slot]);
            }
            return Some((id, field as usize));
        }
        let index = match projection {
            StorageProjection::Index(_, index) => usize::try_from(index).ok()?,
            StorageProjection::Field(_, AggregateOp::TupleField(index)) => index as usize,
            StorageProjection::Field(_, AggregateOp::Field(field)) => {
                let variant = &aggregates.variants[self.variant(value)? as usize];
                if !variant.fields.contains(&field) {
                    return None;
                }
                (field - variant.fields.start) as usize
            }
            StorageProjection::Field(_, AggregateOp::Constructor(_))
            | StorageProjection::ByteOffset(..) => return None,
        };
        if !self.writable.contains(&id) {
            // Values exposed to the evaluator are immutable. Copy a product on
            // the first write through a local, then reuse its field storage.
            let first = storage.fields.len();
            let product = storage.nodes[slot];
            let count = match product {
                Product::Fields { fields, .. } => fields.indices().len(),
                Product::Repeat { length, .. } => usize::try_from(length).ok()?,
                Product::Union { .. } => unreachable!(),
            };
            if index >= count || !self.can_expand(first, count) {
                return None;
            }
            let temporary = id & TEMPORARY != 0;
            let storage = if temporary {
                &mut self.promotion
            } else {
                &mut self.constant
            };
            match product {
                Product::Fields { variant, fields } => {
                    for at in fields.indices() {
                        if let Value::Product(child) = storage.fields[at] {
                            self.writable.remove(&child);
                        }
                    }
                    storage.fields.extend_from_within(fields.indices());
                    let Value::Product(copy) = storage.push(Product::Fields {
                        variant,
                        fields: Edges::new(first, storage.fields.len()),
                    }) else {
                        unreachable!()
                    };
                    id = copy;
                }
                Product::Repeat { element, .. } => {
                    if let Value::Product(child) = element {
                        self.writable.remove(&child);
                    }
                    storage.fields.resize(first + count, element);
                    let Value::Product(copy) = storage.push(Product::Fields {
                        variant: None,
                        fields: Edges::new(first, first + count),
                    }) else {
                        unreachable!()
                    };
                    id = copy;
                }
                Product::Union { .. } => unreachable!(),
            }
            self.writable.insert(id);
        }
        Some((id, index))
    }

    pub(super) fn set_field(&mut self, product: u32, index: usize, value: Value) {
        let storage = self.storage(product & TEMPORARY != 0);
        match &mut storage.nodes[(product & !TEMPORARY) as usize] {
            Product::Fields { fields, .. } => {
                storage.fields[fields.indices().start + index] = value;
            }
            Product::Union {
                field,
                value: stored,
                ..
            } => {
                debug_assert_eq!(*field as usize, index);
                *stored = value;
            }
            Product::Repeat { .. } => unreachable!(),
        }
    }

    pub(super) fn variant(&self, value: Value) -> Option<u32> {
        let Value::Product(id) = value else {
            return None;
        };
        let (storage, id) = self.lookup(id);
        match storage.nodes[id] {
            Product::Fields {
                variant: Some(variant),
                ..
            }
            | Product::Union { variant, .. } => Some(variant),
            _ => None,
        }
    }

    pub(super) fn field(
        &self,
        aggregates: &Aggregates,
        value: Value,
        sel: AggregateOp,
    ) -> Option<Value> {
        let index = match sel {
            AggregateOp::TupleField(index) => index,
            AggregateOp::Field(field) => {
                let variant = &aggregates.variants[self.variant(value)? as usize];
                if !variant.fields.contains(&field) {
                    return None;
                }
                field - variant.fields.start
            }
            AggregateOp::Constructor(_) => unreachable!(),
        };
        self.element(value, u64::from(index))
    }

    pub(super) fn referent(&self, id: u32) -> places::Place {
        let (storage, id) = self.lookup(id);
        storage.referents[id]
    }

    pub(super) fn pointer(&self, id: u32) -> ConstantPointer {
        let (storage, id) = self.lookup(id);
        storage.pointers[id]
    }

    /// The address of a raw-pointer constant that can be a pattern. rustc
    /// admits a thin pointer whose value is an integer address, and rejects
    /// wide pointers and pointers into an allocation.
    fn pattern_address(&self, types: &Types, pointee: TypeId, value: Value) -> Option<u64> {
        let Value::Pointer(id) = value else {
            return None;
        };
        match self.pointer(id).address {
            PointerAddress::Absolute(address) if types.thin_pointee(pointee) => Some(address),
            _ => None,
        }
    }

    pub(super) fn save_referent_value(&mut self, id: u32, value: Value) {
        self.storage(id & TEMPORARY != 0).referents[(id & !TEMPORARY) as usize].value = value;
    }

    pub(super) fn set_text_backing(&mut self, id: u32, ty: TypeId) {
        let referent = &mut self.storage(id & TEMPORARY != 0).referents[(id & !TEMPORARY) as usize];
        debug_assert!(matches!(referent.value, Value::Text(_)));
        referent.ty = Some(ty);
    }

    pub(super) fn heap_allocation(&self, root: LocationRoot) -> Option<HeapAllocation> {
        let LocationRoot::Referent(id) = root else {
            return None;
        };
        let (storage, _) = self.lookup(id);
        storage.heap.as_ref()?.get(&(id & !TEMPORARY)).copied()
    }

    pub(super) fn set_heap_allocation(&mut self, id: u32, allocation: HeapAllocation) {
        self.storage(id & TEMPORARY != 0)
            .heap
            .get_or_insert_with(Box::default)
            .insert(id & !TEMPORARY, allocation);
    }

    pub(super) fn product(&self, id: u32) -> (Option<u32>, Sequence<'_>) {
        let (storage, id) = self.lookup(id);
        match storage.nodes[id] {
            Product::Fields { variant, fields } => {
                (variant, Sequence::Fields(&storage.fields[fields.indices()]))
            }
            Product::Repeat { element, length } => (None, Sequence::Repeat(element, length)),
            Product::Union {
                variant,
                field,
                value,
            } => (Some(variant), Sequence::Union(field, value)),
        }
    }

    pub(super) fn text(&self, id: u32) -> &[u8] {
        let (storage, _) = self.lookup(id);
        storage.text.get(id & !TEMPORARY)
    }

    /// Expand each constant pattern into the pattern of its value.
    /// `constant_wildcards` holds the sites of patterns that const
    /// evaluation tests, where a raw-pointer constant cannot appear.
    pub(super) fn expand(
        &self,
        checker: &mut Checker<'_>,
        expansions: Vec<(PatternId, Value)>,
        constant_wildcards: &[Site],
    ) -> Result<()> {
        if expansions.is_empty() {
            return Ok(());
        }
        let constant_wildcards: HashSet<Site> = constant_wildcards.iter().copied().collect();
        let graph = checker.graph;
        let mut work = PatternExpansion::default();
        let mut source_equality = super::super::equality::SourcePatternEquality::new(graph);
        for (root, value) in expansions {
            let pattern = checker.typed.patterns.nodes[root.index()];
            // Const evaluation already expanded a placeholder it tested.
            if !matches!(pattern.kind, Kind::Wildcard) {
                continue;
            }
            let source = pattern.source;
            if let Some(equality) = &mut source_equality {
                equality.check_root(checker, source, pattern.input)?;
            } else if !checker.equality.supports(
                &checker.typed.types,
                &checker.typed.aggregates,
                pattern.input,
                false,
            )? {
                return Err(
                    graph.type_diagnostic(source, "constant pattern type must implement PartialEq")
                );
            }
            let constant_context = constant_wildcards.contains(&source);
            work.remaining = 1_000_000;
            work.pending.push((root, value, None));
            while let Some((node, value, window)) = work.pending.pop() {
                work.charge(graph, source, 1)?;
                let input = checker.typed.patterns.nodes[node.index()].input;
                if let Some(equality) = &mut source_equality {
                    equality.check_node(checker, source, input)?;
                }
                let types = &checker.typed.types;
                let patterns = &mut checker.typed.patterns;
                let kind = match value {
                    _ if let Shape::Pointer(_, pointee) = types.get(types.storage_base(input)) => {
                        if constant_context {
                            return Err(graph.type_diagnostic(source, super::POINTER_COMPARISON));
                        }
                        let address = self
                            .pattern_address(types, pointee, value)
                            .ok_or_else(|| graph.type_diagnostic(source, POINTER_PATTERN))?;
                        // The address is the pattern's value; exhaustiveness
                        // treats each such pattern as opaque.
                        let range = u32::try_from(patterns.ranges.len())?;
                        let address = u128::from(address);
                        patterns.ranges.push(ranks::Ranks {
                            low: address,
                            high: address,
                        });
                        Kind::Range(range)
                    }
                    Value::Reference(id) => {
                        let Shape::Reference(false, _, referent) = types.get(input) else {
                            return Err(graph.type_diagnostic(
                                source,
                                "mutable constant references require constant memory semantics",
                            ));
                        };
                        let child = patterns.reserve(source, referent);
                        work.pending.push((child, self.referent(id).value, None));
                        Kind::Deref {
                            mutable: false,
                            implicit: false,
                            structural: true,
                            pattern: child,
                        }
                    }
                    Value::Pointer(id)
                        if let ConstantPointer {
                            address: PointerAddress::Subslice { referent, first },
                            metadata,
                        } = self.pointer(id)
                            && let Shape::Reference(false, _, slice) = types.get(input) =>
                    {
                        let child = patterns.reserve(source, slice);
                        work.pending.push((
                            child,
                            self.referent(referent).value,
                            Some((first, metadata)),
                        ));
                        Kind::Deref {
                            mutable: false,
                            implicit: false,
                            structural: true,
                            pattern: child,
                        }
                    }
                    Value::Text(id) => {
                        let mut bytes = self.text(id);
                        if let Some((first, length)) = window {
                            let end = first
                                .checked_add(length)
                                .ok_or(Missing("constant text range"))?;
                            bytes = bytes
                                .get(usize::try_from(first)?..usize::try_from(end)?)
                                .ok_or(Missing("constant text window"))?;
                        }
                        if input == Primitive::Str.ty() {
                            if constant_context && !graph.requests_feature("const_cmp") {
                                return Err(graph.type_diagnostic(source, super::TEXT_COMPARISON));
                            }
                            Kind::Text(patterns.text.intern(bytes))
                        } else {
                            work.charge(graph, source, 2 * bytes.len() as u64)?;
                            patterns.byte_string(types, source, input, bytes)
                        }
                    }
                    Value::Scalar(bits) => {
                        let Some((_, primitive)) = types.scalar_pattern_storage(input) else {
                            return Err(graph.type_diagnostic(
                                source,
                                "constant scalar pattern has no primitive storage",
                            ));
                        };
                        let rank =
                            ranks::rank(primitive, u128::from_ne_bytes(bits)).ok_or_else(|| {
                                graph.type_diagnostic(source, "NaN is not a valid pattern value")
                            })?;
                        let range = u32::try_from(patterns.ranges.len())?;
                        patterns.ranges.push(ranks::Ranks {
                            low: rank,
                            high: rank,
                        });
                        Kind::Range(range)
                    }
                    Value::Variant(variant) => {
                        let first = patterns.fields.len();
                        Kind::Product {
                            variant: Some(variant),
                            fields: Edges::new(first, first),
                        }
                    }
                    Value::Product(id) => {
                        let (variant, sequence) = self.product(id);
                        work.product(checker, source, input, variant, sequence, window)?
                    }
                    _ if matches!(types.get(types.storage_base(input)), Shape::Function { .. }) => {
                        return Err(graph.type_diagnostic(source, POINTER_PATTERN));
                    }
                    _ => {
                        return Err(graph.type_diagnostic(
                            source,
                            "constant value is outside the pattern profile",
                        ));
                    }
                };
                checker.typed.patterns.nodes[node.index()].kind = kind;
            }
        }
        Ok(())
    }
}

type PatternWindow = Option<(u64, u64)>;

const POINTER_PATTERN: &str =
    "function pointers and raw pointers not derived from integers cannot be used in patterns";

#[derive(Default)]
struct PatternExpansion {
    pending: Vec<(PatternId, Value, PatternWindow)>,
    remaining: u64,
}

impl PatternExpansion {
    fn charge(&mut self, graph: &super::Graph, source: Site, count: u64) -> Result<()> {
        self.remaining = self.remaining.checked_sub(count).ok_or_else(|| {
            graph.type_diagnostic(source, "constant pattern expansion work budget exceeded")
        })?;
        Ok(())
    }

    fn product(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        input: TypeId,
        variant: Option<u32>,
        sequence: Sequence<'_>,
        window: PatternWindow,
    ) -> Result<Kind<TypeId>> {
        let length = match &sequence {
            Sequence::Fields(fields) => fields.len() as u64,
            Sequence::Repeat(_, length) => *length,
            Sequence::Union(..) => {
                return Err(checker.graph.type_diagnostic(
                    source,
                    "constant union cannot be used as a structural pattern",
                ));
            }
        };
        let (start, count) = window.unwrap_or((0, length));
        self.charge(checker.graph, source, count)?;
        let end = start
            .checked_add(count)
            .filter(|&end| end <= length)
            .ok_or(Missing("constant product range"))?;
        let elements = if let Sequence::Fields(fields) = sequence {
            Sequence::Fields(&fields[usize::try_from(start)?..usize::try_from(end)?])
        } else {
            sequence
        };
        let count = u32::try_from(count)?;
        let begin = checker.typed.patterns.fields.len();
        let base = self.pending.len();
        let mut shared = None;
        let shape = checker.typed.types.get(input);
        for index in 0..count {
            let (member, ty) = match shape {
                Shape::Tuple(elements) => (
                    Member::Tuple(index),
                    checker.typed.types.lists.get(elements)[index as usize],
                ),
                Shape::Array(element, _) | Shape::Slice(element) => {
                    (Member::index(u64::from(index)), element)
                }
                Shape::Aggregate(..) => {
                    let variant = &checker.typed.aggregates.variants
                        [variant.ok_or(Missing("variant"))? as usize];
                    let field = variant.fields.start + index;
                    let ty = checker
                        .resolve_applied_field(source, input, field)?
                        .unwrap_or_else(|| checker.typed.aggregates.fields[field as usize].ty);
                    (Member::Nominal(field), ty)
                }
                _ => unreachable!(),
            };
            let patterns = &mut checker.typed.patterns;
            let child = if let Some(child) = shared {
                child
            } else {
                let child = patterns.reserve(source, ty);
                let value = match &elements {
                    Sequence::Fields(fields) => fields[index as usize],
                    Sequence::Repeat(value, _) => {
                        shared = Some(child);
                        *value
                    }
                    Sequence::Union(..) => unreachable!(),
                };
                self.pending.push((child, value, None));
                child
            };
            patterns.fields.push(Field {
                member,
                pattern: child,
            });
        }
        self.pending[base..].reverse();
        let patterns = &checker.typed.patterns;
        let fields = Edges::new(begin, patterns.fields.len());
        Ok(if matches!(shape, Shape::Slice(_)) {
            Kind::Slice {
                minimum: count,
                exact: true,
                fields,
            }
        } else {
            Kind::Product { variant, fields }
        })
    }
}

pub(in crate::names::types) enum Sequence<'a> {
    Fields(&'a [Value]),
    Repeat(Value, u64),
    Union(u32, Value),
}

fn constructor_variant(typed: &TypedCrate, operand: Option<Value>) -> Result<u32> {
    match operand {
        Some(Value::Constructor(variant, _)) => Ok(variant),
        Some(Value::SpecializedFunction(ty)) => {
            let Shape::Item(def, ..) = typed.types.get(ty) else {
                return Err(Missing("specialized constant constructor").into());
            };
            let &(_, variant) = typed
                .aggregates
                .constructors
                .get(&def)
                .ok_or(Missing("constant constructor variant"))?;
            Ok(variant)
        }
        _ => Err(Missing("constant constructor operand").into()),
    }
}

impl Evaluation<'_, '_> {
    fn update_variant(&mut self, key: Key, site: Site) -> FactResult<u32> {
        self.index_operations(key)?;
        let Some(&Operation::Aggregate(AggregateOp::Constructor(variant))) =
            self.operations.get(&site)
        else {
            return Err(Missing("constant update constructor"));
        };
        Ok(variant)
    }

    pub(super) fn update_base(
        &mut self,
        key: Key,
        site: Site,
        fields: Children,
        rest: Option<super::NodeId>,
        loan_runtime: bool,
    ) -> Result<Option<super::NodeId>> {
        let Some(base) = rest else {
            return Ok(None);
        };
        // A runtime update that supplies every field consumes no storage
        // from the base. Keep its ownership checks in the body.
        let variant = if loan_runtime {
            let variant = self.update_variant(key, site)?;
            let supplied = self
                .checker
                .children(site, fields)
                .filter_map(|field| self.checker.graph.unwrapped(field))
                .count();
            if supplied
                == self.checker.typed.aggregates.variants[variant as usize]
                    .fields
                    .len()
            {
                return Ok(None);
            }
            Some(variant)
        } else {
            None
        };
        let base = site.child(base);
        if let Some(owned) = self.owned_drop_base(key, base)? {
            return Err(self.destruction_error(owned));
        }
        self.validate_update(key, site, fields, base, variant)?;
        Ok(rest)
    }

    fn validate_update(
        &mut self,
        key: Key,
        site: Site,
        fields: Children,
        base: Site,
        variant: Option<u32>,
    ) -> Result<()> {
        let base_ty = self.constant_type(base);
        if self.checker.typed.types.is_copy(base_ty) {
            return Ok(());
        }
        let access = self.const_access(base);
        if access == places::Access::Owned {
            return Ok(());
        }
        let variant = if let Some(variant) = variant {
            variant
        } else {
            self.update_variant(key, site)?
        };
        let aggregates = &self.checker.typed.aggregates;
        let types = &self.checker.typed.types;
        let noncopy = *self
            .noncopy_fields
            .entry((base_ty, variant))
            .or_insert_with(|| {
                aggregates.variants[variant as usize]
                    .fields
                    .clone()
                    .filter(|&field| !types.is_copy(aggregates.field_type(base_ty, field)))
                    .count()
            });
        if noncopy == 0 {
            return Ok(());
        }
        let supplied_noncopy = self
            .checker
            .children(site, fields)
            .filter_map(|field| self.checker.graph.unwrapped(field))
            .filter(|field| {
                let Operation::Aggregate(AggregateOp::Field(id)) = self.operations[field] else {
                    unreachable!()
                };
                !types.is_copy(aggregates.field_type(base_ty, id))
            })
            .count();
        if supplied_noncopy != noncopy {
            self.check_read(access, base_ty, base)?;
        }
        Ok(())
    }

    pub(super) fn constructor_callee(&self, site: Site) -> Option<u32> {
        let typed = &self.checker.typed;
        let Shape::Item(def, ..) = typed.types.get(self.constant_type(site)) else {
            return None;
        };
        typed
            .aggregates
            .constructors
            .get(&def)
            .map(|&(_, variant)| variant)
    }

    pub(super) fn library_record_call(&self, site: Site) -> Option<u32> {
        let Shape::Item(def, ..) = self.checker.typed.types.get(self.constant_type(site)) else {
            return None;
        };
        self.library_record_variant(def)
    }

    pub(super) fn library_record_variant(&self, def: DefId) -> Option<u32> {
        let graph = self.checker.graph;
        let typed = &self.checker.typed;
        let owner = if let Some((manual, _)) = graph
            .manually_drop
            .as_deref()
            .filter(|(manual, _)| def == manual.new)
        {
            manual.definition
        } else {
            graph.atomic_constructor(def)?
        };
        let template = typed.definitions[owner.index()]?;
        let Shape::Aggregate(_, nominal, ..) = typed.types.get(template) else {
            unreachable!()
        };
        Some(typed.aggregates.nominals[nominal as usize].variants.start)
    }

    pub(super) fn constant_type(&self, site: Site) -> TypeId {
        let ty = self.checker.typed.expression_type(site);
        self.instance.map_or(ty, |instance| instance.ty(ty))
    }

    pub(super) fn product_expression(&mut self, site: Site) -> Result<()> {
        let start = self.values.len();
        match self.checker.syntax(site) {
            Syntax::Array(children) | Syntax::Tuple(children) => {
                self.tasks
                    .push(super::Task::Product(Task::Pack { start, call: false }));
                self.tasks.extend(
                    self.checker
                        .children(site, children)
                        .rev()
                        .filter_map(|site| self.checker.graph.unwrapped(site))
                        .map(super::Task::Eval),
                );
            }
            Syntax::Call(callee, args) => {
                let callee = site.child(callee);
                let variant = self.library_record_call(callee);
                let pack = variant.map_or(Task::Pack { start, call: true }, |variant| {
                    Task::Variant(variant, start)
                });
                self.tasks.push(super::Task::Product(pack));
                self.tasks.extend(
                    self.checker
                        .children(site, args)
                        .rev()
                        .filter_map(|site| self.checker.graph.unwrapped(site))
                        .map(super::Task::Eval),
                );
                if variant.is_none() {
                    self.tasks.push(super::Task::Eval(callee));
                }
            }
            Syntax::Range(_, lower, upper) => {
                let Shape::Aggregate(_, nominal, ..) =
                    self.checker.typed.types.get(self.constant_type(site))
                else {
                    unreachable!();
                };
                let variant = self.checker.typed.aggregates.nominals[nominal as usize]
                    .variants
                    .start;
                self.tasks
                    .push(super::Task::Product(Task::Variant(variant, start)));
                self.tasks.extend(
                    [upper, lower]
                        .into_iter()
                        .flatten()
                        .map(|node| super::Task::Eval(site.child(node))),
                );
            }
            Syntax::Struct(_, fields, base) => self.record_expression(site, fields, base)?,
            Syntax::Repeat(value, _) => {
                let ty = self.specialized_constant_type(site)?;
                let Shape::Array(_, length) = self.checker.typed.types.get(ty) else {
                    return Err(self
                        .checker
                        .error(site, "constant value retains an unresolved const parameter"));
                };
                let length = array_length(length);
                if length == 0
                    && matches!(self.operations.get(&site), Some(Operation::ConstantRepeat))
                {
                    self.values.push(
                        self.products
                            .storage(self.active.is_empty() && !self.retaining_promotion)
                            .pack(None, std::iter::empty()),
                    );
                } else {
                    self.tasks.extend([
                        super::Task::Product(Task::Repeat(length)),
                        super::Task::Eval(site.child(value)),
                    ]);
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn record_expression(
        &mut self,
        site: Site,
        fields: Children,
        base: Option<super::NodeId>,
    ) -> Result<()> {
        let Some(&Operation::Aggregate(AggregateOp::Constructor(variant))) =
            self.operations.get(&site)
        else {
            return Err(Missing("constant record constructor").into());
        };
        let aggregates = &self.checker.typed.aggregates;
        let owner = aggregates.variants[variant as usize].owner;
        if aggregates.nominals[owner as usize].is_union {
            self.check_union_image(site, variant)?;
        }
        let start = self.values.len();
        let first = self.record_fields.len();
        let base = base.map(|node| site.child(node));
        let load = base.is_some()
            && self
                .checker
                .children(site, fields)
                .filter_map(|field| self.checker.graph.unwrapped(field))
                .count()
                < self.checker.typed.aggregates.variants[variant as usize]
                    .fields
                    .len();
        // With every field supplied, a runtime update base contributes
        // only its side effects. Body IR still evaluates it. As in the
        // eligibility check, do not execute it to build the promoted value.
        let base = base.filter(|_| load || !self.runtime_promotion || !self.active.is_empty());
        self.tasks.push(super::Task::Product(Task::Record {
            variant,
            start,
            fields: first,
            update: base.is_some(),
        }));
        if let Some(base) = base {
            self.tasks
                .push(super::Task::Place(places::Task::Update(load)));
            self.tasks
                .push(super::Task::Place(places::Task::Eval(base)));
        }
        for field in self
            .checker
            .children(site, fields)
            .rev()
            .filter_map(|site| self.checker.graph.unwrapped(site))
        {
            let Syntax::FieldInit(_, value) = self.checker.syntax(field) else {
                return Err(Missing("constant record field").into());
            };
            let Some(&Operation::Aggregate(AggregateOp::Field(id))) = self.operations.get(&field)
            else {
                return Err(Missing("constant record field").into());
            };
            self.record_fields.push(id);
            self.tasks.push(super::Task::Eval(field.child(value)));
        }
        Ok(())
    }

    fn check_union_image(&mut self, source: Site, variant: u32) -> Result<()> {
        const SCALAR_IMAGE_LIMIT: u64 = 64 * 1024;
        let ty = self.specialized_constant_type(source)?;
        if self.products.union_sizes.contains_key(&ty) {
            return Ok(());
        }
        let size = self.transfer_layout(ty)?.size;
        if size <= SCALAR_IMAGE_LIMIT {
            self.products.union_sizes.insert(ty, usize::try_from(size)?);
            return Ok(());
        }
        // Large aggregate unions use ordinary aggregate storage. Only the
        // scalar image contract imposes the smaller, per-image limit.
        let typed = &self.checker.typed;
        let mut fields = typed.aggregates.variants[variant as usize].fields.clone();
        if fields.all(|field| {
            let child = typed.aggregates.field_type(ty, field);
            matches!(typed.types.get(child), Shape::Primitive(_))
        }) {
            return Err(self
                .checker
                .error(source, "constant scalar union image exceeds 64 KiB"));
        }
        Ok(())
    }

    pub(super) fn product_task(&mut self, task: &Task) -> Result<()> {
        let promotion = self.active.is_empty() && !self.retaining_promotion;
        let storage = self.products.storage(promotion);
        let value = match *task {
            Task::Pack { start, call } => {
                let variant = call
                    .then(|| {
                        constructor_variant(&self.checker.typed, self.values.get(start).copied())
                    })
                    .transpose()?;
                let result = storage.pack(
                    variant,
                    self.values[start + usize::from(call)..].iter().copied(),
                );
                self.values.truncate(start);
                result
            }
            Task::Record {
                variant,
                start,
                fields,
                update,
            } => {
                let info = &self.checker.typed.aggregates.variants[variant as usize];
                if self.checker.typed.aggregates.nominals[info.owner as usize].is_union {
                    debug_assert!(!update);
                    debug_assert_eq!(self.record_fields.len(), fields + 1);
                    debug_assert_eq!(self.values.len(), start + 1);
                    let value = storage.union(
                        variant,
                        self.record_fields
                            .pop()
                            .ok_or(Missing("record fields entry"))?,
                        pop_value(&mut self.values)?,
                    );
                    self.values.push(value);
                    return Ok(());
                }
                let count = info.fields.len();
                let first = storage.fields.len();
                let supplied = self.record_fields.len() - fields;
                let base = update.then(|| pop_value(&mut self.values)).transpose()?;
                storage.fields.resize(first + count, Value::Unfilled);
                for (id, value) in self
                    .record_fields
                    .drain(fields..)
                    .rev()
                    .zip(self.values.drain(start..))
                {
                    storage.fields[first + (id - info.fields.start) as usize] = value;
                }
                if let Some(base) = base
                    && supplied < count
                {
                    // Validation already checked which inherited fields can be read.
                    for index in 0..count {
                        if matches!(
                            self.products.storage(promotion).fields[first + index],
                            Value::Unfilled
                        ) {
                            let base = self
                                .products
                                .element(base, index as u64)
                                .ok_or(Missing("element"))?;
                            self.products.storage(promotion).fields[first + index] = base;
                        }
                    }
                }
                if count == 0 {
                    Value::Variant(variant)
                } else {
                    self.products.storage(promotion).push(Product::Fields {
                        variant: Some(variant),
                        fields: Edges::new(first, first + count),
                    })
                }
            }
            Task::Variant(variant, start) => {
                storage.pack(Some(variant), self.values.drain(start..))
            }
            Task::Repeat(length) => {
                let element = pop_value(&mut self.values)?;
                storage.push(Product::Repeat { element, length })
            }
        };
        self.values.push(value);
        Ok(())
    }
}
