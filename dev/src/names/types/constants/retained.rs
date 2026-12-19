use super::{
    ConstantPointer, DefId, Evaluation, HashMap, HashSet, Initializer, InitializerKind,
    LocationRoot, NonZeroU32, PointerAddress, Result, Site, StorageProjection, Task, TypeId, Value,
    places, products, regions, site_key,
};
use crate::names::types::FactResult;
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
