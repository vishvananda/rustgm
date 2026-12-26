use super::{
    Checker, ConstantPointer, DefId, Evaluation, HashMap, HashSet, Initializer, InitializerKind,
    LocationRoot, NonZeroU32, PointerAddress, Result, Shape, Site, StorageProjection, Task, TypeId,
    Value, places, products, regions, site_key, store,
};
use crate::names::types::FactResult;
use crate::names::types::metadata::InlinePayload;
use crate::source::Missing;
use products::{Products, Sequence};

#[derive(Clone, Copy)]
pub(in crate::names::types) struct TypedValue {
    pub(in crate::names::types) ty: TypeId,
    pub(in crate::names::types) value: Value,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) enum PromotionOwner {
    Definition(DefId),
    Inline(Site),
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct NamedValue {
    pub(in crate::names::types) def: DefId,
    pub(in crate::names::types) value: TypedValue,
    pub(in crate::names::types) kind: InitializerKind,
}

impl NamedValue {
    pub(super) fn new(init: Initializer, value: Value) -> Self {
        Self {
            def: init.def,
            value: TypedValue { ty: init.ty, value },
            kind: init.kind,
        }
    }
}

pub(in crate::names::types) enum Reference {
    Located(NonZeroU32, TypeId),
    Owned { ty: Option<TypeId>, value: Value },
}

#[derive(Default)]
pub(in crate::names::types) struct Data {
    pub(super) products: Products,
    pub(super) inline: Vec<super::inline::InlineValue>,
    pub(in crate::names::types) inline_body_count: usize,
    pub(super) instance_inline: Option<Box<HashMap<(DefId, Site), TypedValue>>>,
    pub(in crate::names::types) imported_inline:
        Option<Box<HashMap<(DefId, crate::names::metadata::InlineId), TypedValue>>>,
    pub(in crate::names::types) imported_empty_repeats:
        Option<Box<HashSet<(DefId, crate::names::metadata::InlineId)>>>,
    pub(in crate::names::types) arguments: Vec<Value>,
    pub(in crate::names::types) folded_definitions: HashSet<DefId>,
    pub(super) named: Vec<NamedValue>,
    pub(in crate::names::types) imported: HashMap<DefId, TypedValue>,
    pub(super) promoted: HashMap<Site, TypedValue>,
    pub(super) instance_promotions: HashMap<(DefId, Site), TypedValue>,
    pub(super) associated: Option<Box<super::associated::Values>>,
    pub(in crate::names::types) inspected_promotions: Vec<(PromotionOwner, u32, TypedValue)>,
}

type ParentProjection = (NonZeroU32, StorageProjection);

impl Data {
    pub(super) fn new(
        named: Vec<NamedValue>,
        products: Products,
        associated: Option<Box<super::associated::Values>>,
    ) -> Self {
        Self {
            products,
            named,
            associated,
            ..Self::default()
        }
    }

    pub(in crate::names::types) fn named(&self, def: DefId) -> FactResult<NamedValue> {
        if let Some(&value) = self.imported.get(&def) {
            return Ok(NamedValue {
                def,
                value,
                kind: InitializerKind::Const,
            });
        }
        self.local_named(def)
            .ok_or(Missing("evaluated named constant"))
    }

    pub(in crate::names::types) fn local_named(&self, def: DefId) -> Option<NamedValue> {
        let index = self
            .named
            .binary_search_by_key(&def, |entry| entry.def)
            .ok()?;
        Some(self.named[index])
    }

    pub(in crate::names::types) fn associated_value(
        &self,
        body: DefId,
        operand: super::super::declarations::traits::constants::ConstantOperand,
    ) -> Option<(u32, TypedValue)> {
        self.associated.as_ref()?.get(body, operand)
    }

    pub(in crate::names::types) fn promoted(
        &self,
        def: DefId,
        site: Site,
    ) -> Option<(Option<DefId>, TypedValue)> {
        if let Some(&value) = self.promoted.get(&site) {
            return Some((None, value));
        }
        self.instance_promotions
            .get(&(def, site))
            .copied()
            .map(|value| (Some(def), value))
    }

    pub(in crate::names::types) fn inline_value(
        &self,
        body: DefId,
        site: Site,
    ) -> Option<(Option<DefId>, TypedValue)> {
        if let Ok(index) = self
            .inline
            .binary_search_by_key(&site_key(site), |value| site_key(value.source))
        {
            let entry = &self.inline[index];
            if let Some(value) = entry.value() {
                return Some((
                    None,
                    TypedValue {
                        ty: entry.ty,
                        value,
                    },
                ));
            }
        }
        self.instance_inline
            .as_ref()?
            .get(&(body, site))
            .copied()
            .map(|value| (Some(body), value))
    }

    pub(in crate::names::types) fn reference(&self, id: u32) -> FactResult<Reference> {
        let place = self.products.referent(id);
        Ok(if let Some(path) = place.origin {
            Reference::Located(path, place.ty.ok_or(Missing("located referent type"))?)
        } else {
            Reference::Owned {
                ty: place.ty,
                value: place.value,
            }
        })
    }

    pub(in crate::names::types) fn pointer(&self, id: u32) -> ConstantPointer {
        self.products.pointer(id)
    }

    pub(in crate::names::types) fn heap_alignment(&self, id: u32) -> Option<u32> {
        self.products
            .heap_allocation(LocationRoot::Referent(id))
            .map(|allocation| allocation.align)
    }

    pub(in crate::names::types) fn image(&self, id: u32) -> &super::image::Image {
        self.products.image(id)
    }

    pub(in crate::names::types) fn location(
        &self,
        id: NonZeroU32,
    ) -> (LocationRoot, Option<ParentProjection>) {
        let place = self.products.location(id);
        (place.root, place.parent.zip(place.projection))
    }

    pub(in crate::names::types) fn initializer_definition(&self, index: usize) -> DefId {
        self.named[index].def
    }

    pub(in crate::names::types) fn product(&self, id: u32) -> (Option<u32>, Sequence<'_>) {
        self.products.product(id)
    }

    pub(in crate::names::types) fn bytes(&self, id: u32) -> &[u8] {
        self.products.text(id)
    }
}

impl Evaluation<'_, '_> {
    pub(super) fn pattern_referents(&mut self, site: Site, value: Value) -> Result<()> {
        let mut work = vec![value];
        let mut seen = HashSet::default();
        while let Some(value) = work.pop() {
            match value {
                Value::Reference(id) if seen.insert((id, true)) => {
                    let place = self.products.referent(id);
                    if self.has_expired_local(place) {
                        let borrow = self
                            .pattern_borrows
                            .as_ref()
                            .and_then(|sites| sites.get(&id))
                            .copied()
                            .unwrap_or(site);
                        return Err(self.checker.error(borrow, regions::OUTLIVES));
                    }
                    let value = if matches!(place.value, Value::Unfilled) {
                        // Const evaluation can expand a pattern while it runs.
                        let floor = self.tasks.len();
                        self.tasks.push(Task::Place(places::Task::Load(place)));
                        let value = if floor == 0 {
                            self.evaluate_tasks(site, false)?
                        } else {
                            self.evaluate_tasks_above(site, false, floor)?
                        };
                        self.products.save_referent_value(id, value);
                        value
                    } else {
                        place.value
                    };
                    work.push(value);
                }
                Value::Pointer(id)
                    if let PointerAddress::Subslice { referent, .. } =
                        self.products.pointer(id).address =>
                {
                    work.push(Value::Reference(referent));
                }
                Value::Product(id) if seen.insert((id, false)) => {
                    match self.products.product(id).1 {
                        Sequence::Fields(fields) => work.extend(fields),
                        Sequence::Union(_, value) => work.push(value),
                        Sequence::Repeat(element, length) if length != 0 => work.push(element),
                        Sequence::Repeat(..) => {}
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct ConstantStorageWalk {
    pending: Vec<TypedValue>,
    extra_types: Vec<TypeId>,
    seen_types: HashSet<TypeId>,
    seen_values: HashSet<(TypeId, Value)>,
    seen_referents: HashSet<u32>,
    seen_images: HashSet<u32>,
    referent_work: Vec<u32>,
}

impl Checker<'_> {
    pub(super) fn prepare_value_graph_types(&mut self, types: &[TypeId]) -> Result<()> {
        if !self.status.aggregate_properties_ready || self.pending_fields.is_some() {
            return Ok(());
        }
        let mut seen = HashSet::default();
        for &ty in types {
            if seen.insert(ty) {
                self.prepare_constant_storage_type(ty)?;
            }
        }
        Ok(())
    }

    pub(super) fn prepare_constant_values(&mut self, roots: &[TypedValue]) -> Result<()> {
        if !self.for_lowir
            || !self.status.aggregate_properties_ready
            || self.pending_fields.is_some()
            || roots.is_empty()
        {
            return Ok(());
        }
        self.prepare_constant_graph(roots.to_vec(), Vec::new())
    }

    pub(super) fn prepare_retained_constant_storage(&mut self) -> Result<()> {
        if !self.for_lowir
            || !self.status.aggregate_properties_ready
            || self.pending_fields.is_some()
        {
            return Ok(());
        }
        let mut pending = Vec::new();
        if let Some(data) = self.typed.data.as_deref() {
            pending.extend(data.named.iter().map(|entry| entry.value));
            pending.extend(data.imported.values().copied());
            pending.extend(data.inline.iter().filter_map(|entry| {
                entry.value().map(|value| TypedValue {
                    ty: entry.ty,
                    value,
                })
            }));
            if let Some(values) = &data.instance_inline {
                pending.extend(values.values().copied());
            }
            if let Some(values) = &data.imported_inline {
                pending.extend(values.values().copied());
            }
            pending.extend(data.promoted.values().copied());
            pending.extend(data.instance_promotions.values().copied());
            if let Some(associated) = &data.associated {
                pending.extend(associated.retained_values());
            }
        }
        let mut extra_types = Vec::new();
        for graph in self.typed.imported_value_graphs.values() {
            extra_types.extend(graph.storage_types());
        }
        if let Some(inlines) = &self.typed.imported_inline {
            for inline in inlines.values() {
                if let InlinePayload::Value(graph) = &inline.payload {
                    extra_types.extend(graph.storage_types());
                }
            }
        }
        extra_types.extend(self.typed.imported_statics.values().map(|info| info.ty));
        if let Some(layout) = &self.typed.caller_layout {
            extra_types.push(layout.location);
            extra_types.push(layout.filename);
        }
        if let Some(opaque) = &self.typed.types.opaque_storage {
            extra_types.extend(opaque.values().copied());
        }
        self.prepare_constant_graph(pending, extra_types)
    }

    fn prepare_constant_graph(
        &mut self,
        pending: Vec<TypedValue>,
        extra_types: Vec<TypeId>,
    ) -> Result<()> {
        let mut walk = ConstantStorageWalk {
            pending,
            extra_types,
            ..ConstantStorageWalk::default()
        };
        loop {
            while let Some(ty) = walk.extra_types.pop() {
                if walk.seen_types.insert(ty) {
                    self.prepare_constant_storage_type(ty)?;
                }
            }
            let Some(value) = walk.pending.pop() else {
                break;
            };
            if !walk.seen_values.insert((value.ty, value.value)) {
                continue;
            }
            if walk.seen_types.insert(value.ty) {
                self.prepare_constant_storage_type(value.ty)?;
            }
            self.expand_constant_storage_value(value, &mut walk);
        }
        Ok(())
    }

    fn expand_constant_storage_value(&self, value: TypedValue, walk: &mut ConstantStorageWalk) {
        let Some(data) = self.typed.data.as_deref() else {
            return;
        };
        match value.value {
            Value::Product(id) => {
                let (variant, sequence) = data.product(id);
                match sequence {
                    Sequence::Fields(fields) => {
                        for (index, &child) in fields.iter().enumerate() {
                            if let Some(ty) =
                                self.typed.constant_element_type(value.ty, variant, index)
                            {
                                walk.pending.push(TypedValue { ty, value: child });
                            }
                        }
                    }
                    Sequence::Repeat(element, length) if length != 0 => {
                        if let Some(ty) = self.typed.constant_element_type(value.ty, None, 0) {
                            walk.pending.push(TypedValue { ty, value: element });
                        }
                    }
                    Sequence::Union(field, child) => {
                        let owner = self
                            .typed
                            .types
                            .storage_base(self.typed.types.revealed(value.ty).unwrap_or(value.ty));
                        let ty = self.typed.aggregates.field_type(owner, field);
                        walk.pending.push(TypedValue { ty, value: child });
                    }
                    Sequence::Repeat(..) => {}
                }
            }
            Value::Reference(id) => walk.referent_work.push(id),
            Value::Pointer(id) => match data.pointer(id).address {
                PointerAddress::Referent(referent) | PointerAddress::Subslice { referent, .. } => {
                    walk.referent_work.push(referent);
                }
                PointerAddress::Vtable { concrete, .. } => walk.extra_types.push(concrete),
                PointerAddress::Absolute(_) | PointerAddress::TypeIdentity { .. } => {}
            },
            Value::Image(id) if walk.seen_images.insert(id) => {
                for (_, _, ty, child) in data.image(id).relocations() {
                    walk.pending.push(TypedValue { ty, value: child });
                }
            }
            _ => {}
        }
        while let Some(id) = walk.referent_work.pop() {
            if !walk.seen_referents.insert(id) {
                continue;
            }
            let Ok(reference) = data.reference(id) else {
                continue;
            };
            match reference {
                Reference::Owned {
                    ty: Some(ty),
                    value,
                } => walk.pending.push(TypedValue { ty, value }),
                Reference::Owned { ty: None, .. } => {}
                Reference::Located(mut path, ty) => {
                    walk.extra_types.push(ty);
                    let root = loop {
                        let (root, edge) = data.location(path);
                        let Some((parent, projection)) = edge else {
                            break root;
                        };
                        match projection {
                            StorageProjection::Field(owner, _)
                            | StorageProjection::Index(owner, _)
                            | StorageProjection::ByteOffset(owner, _) => {
                                walk.extra_types.push(owner);
                            }
                        }
                        path = parent;
                    };
                    match root {
                        LocationRoot::Referent(root) => walk.referent_work.push(root),
                        LocationRoot::Static(index) => {
                            walk.extra_types
                                .extend(data.named.get(index as usize).map(|entry| entry.value.ty));
                        }
                        LocationRoot::ImportedStatic(_) | LocationRoot::Local(_) => {}
                    }
                }
            }
        }
    }

    fn prepare_constant_storage_type(&mut self, ty: TypeId) -> Result<()> {
        if !self.status.aggregate_properties_ready
            || self.pending_fields.is_some()
            || self.typed.types.has_parameters(ty)
        {
            return Ok(());
        }
        self.prepare_applications()?;
        let ty = self
            .typed
            .types
            .storage_base(self.typed.types.revealed(ty).unwrap_or(ty));
        if self.typed.types.has_parameters(ty) {
            return Ok(());
        }
        match self.typed.types.get(ty) {
            Shape::Reference(_, _, pointee) | Shape::Pointer(_, pointee) => {
                let pointee = self
                    .typed
                    .types
                    .storage_base(self.typed.types.revealed(pointee).unwrap_or(pointee));
                let unsized_or_projected = !self.typed.types.sized(pointee)
                    || matches!(
                        self.typed.types.get(pointee),
                        Shape::Aggregate(_, nominal, ..)
                            if self.typed.aggregates.nominals[nominal as usize].projected_fields
                    );
                if unsized_or_projected
                    && !self.typed.types.has_parameters(pointee)
                    && !matches!(
                        self.typed.types.get(pointee),
                        Shape::Reference(..) | Shape::Pointer(..)
                    )
                {
                    self.prepare_storage_layout_type(pointee)?;
                }
                Ok(())
            }
            _ => self.prepare_storage_layout_type(ty),
        }
    }

    fn prepare_storage_layout_type(&mut self, ty: TypeId) -> Result<()> {
        if !self.for_lowir {
            return self.prepare_aggregate_storage_fields(ty);
        }
        for _ in 0..16 {
            let before = self.typed.types.shapes.len();
            self.prepare_storage_use(ty)?;
            if self.storage_use_prepared(ty) {
                break;
            }
            self.prepare_aggregate_storage_fields(ty)?;
            if self.typed.types.shapes.len() == before {
                break;
            }
        }
        Ok(())
    }

    fn prepare_aggregate_storage_fields(&mut self, ty: TypeId) -> Result<()> {
        if let Shape::Aggregate(_, nominal, _, args) = self.typed.types.get(ty) {
            let projected = self.typed.aggregates.nominals[nominal as usize].projected_fields;
            if (args != store::List::EMPTY || projected)
                && !self.typed.aggregates.has_applied_fields(ty)
            {
                self.prepare_application(ty)?;
            }
            if projected {
                self.prepare_storage_fields(ty)?;
            }
        }
        Ok(())
    }
}
