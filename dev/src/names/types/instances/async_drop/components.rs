use super::{
    Checker, DefId, HashMap, List, Missing, Primitive, Result, Role, Selection, Shape, Site,
    TypeId, ir, store,
};
use crate::names::types::FactResult;
use crate::source::output_index;
use std::ops::Range;

#[derive(Clone, Copy)]
pub(in crate::names::types) enum ComponentPlace {
    Tuple(u32),
    Field(u32),
    Element,
    Box(u32),
}

#[derive(Clone)]
pub(in crate::names::types) enum ComponentsKind {
    Product,
    Sum(Box<[(u32, Range<usize>)]>),
    Array { length: Option<u64>, cursor: u32 },
    Box,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Component {
    pub(in crate::names::types) target: TypeId,
    pub(in crate::names::types) place: ComponentPlace,
    pub(in crate::names::types) child: Option<TypeId>,
    pub(in crate::names::types) slot: u32,
    pub(in crate::names::types) sync: Option<ir::RecipeId>,
    pub(in crate::names::types) resume: Option<(DefId, TypeId)>,
}

#[derive(Clone)]
pub(in crate::names::types) struct AsyncDropComponents {
    pub(in crate::names::types) kind: ComponentsKind,
    pub(in crate::names::types) fields: Box<[Component]>,
    pub(super) storage_ready: bool,
}

impl AsyncDropComponents {
    pub(super) fn assign_storage(&mut self, storage: &mut Vec<TypeId>) -> FactResult<()> {
        use std::collections::hash_map::Entry;
        if let ComponentsKind::Array { ref mut cursor, .. } = self.kind {
            *cursor = output_index(storage.len())?;
            storage.push(Primitive::Integer(crate::literal::number::IntType::Usize).ty());
        }
        let mut slots = HashMap::default();
        for field in &mut self.fields {
            if let Some(child) = field.child {
                field.slot = match slots.entry(child) {
                    Entry::Occupied(entry) => *entry.get(),
                    Entry::Vacant(entry) => {
                        let slot = output_index(storage.len())?;
                        storage.push(child);
                        entry.insert(slot);
                        slot
                    }
                };
            }
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(super) fn plan_async_drop_components(
        &mut self,
        site: Site,
        id: store::OpaqueId,
        target: TypeId,
        ancestors: &mut Vec<TypeId>,
    ) -> Result<Option<AsyncDropComponents>> {
        let crate_data = &self.typed;
        let types = &crate_data.types;
        let mut candidates = Vec::new();
        let mut variants = Vec::new();
        let kind = if let Some((field, payload)) = crate_data.aggregates.box_storage(types, target)
        {
            candidates.push((ComponentPlace::Box(field), payload));
            ComponentsKind::Box
        } else {
            match types.get(target) {
                Shape::Tuple(fields) => {
                    for (index, &ty) in types.lists.get(fields).iter().enumerate() {
                        candidates.push((ComponentPlace::Tuple(output_index(index)?), ty));
                    }
                    ComponentsKind::Product
                }
                Shape::Aggregate(def, nominal, ..)
                    if self.graph.role(Role::ManuallyDrop) != Some(def)
                        && !crate_data.aggregates.is_union(types, target) =>
                {
                    let layout = &crate_data.aggregates.nominals[nominal as usize];
                    for variant in layout.variants.clone() {
                        let start = candidates.len();
                        for field in crate_data.aggregates.variants[variant as usize]
                            .fields
                            .clone()
                        {
                            candidates.push((
                                ComponentPlace::Field(field),
                                crate_data.aggregates.field_type(target, field),
                            ));
                        }
                        if layout.is_enum {
                            variants.push((variant, start..candidates.len()));
                        }
                    }
                    ComponentsKind::Product
                }
                Shape::Array(element, words) if store::array_length(words) != 0 => {
                    candidates.push((ComponentPlace::Element, element));
                    ComponentsKind::Array {
                        length: Some(store::array_length(words)),
                        cursor: 0,
                    }
                }
                Shape::Slice(element) => {
                    candidates.push((ComponentPlace::Element, element));
                    ComponentsKind::Array {
                        length: None,
                        cursor: 0,
                    }
                }
                _ => return Ok(None),
            }
        };
        let mut fields = Vec::with_capacity(candidates.len());
        for (place, target) in candidates {
            let child = if self.typed.types.is_copy(target) {
                None
            } else {
                let frame = self.prepare_async_drop_storage(site, id, target, ancestors)?;
                let types = &self.typed.types;
                (types
                    .async_drop_bodies
                    .as_ref()
                    .is_some_and(|bodies| bodies.contains_key(&frame))
                    || types
                        .async_drop_components
                        .as_ref()
                        .is_some_and(|components| components.contains_key(&frame)))
                .then_some(frame)
            };
            fields.push(Component {
                target,
                place,
                child,
                slot: 0,
                resume: None,
                sync: None,
            });
        }
        if fields.iter().all(|field| field.child.is_none()) {
            return Ok(None);
        }
        let kind = if variants.is_empty() {
            kind
        } else {
            ComponentsKind::Sum(variants.into_boxed_slice())
        };
        Ok(Some(AsyncDropComponents {
            kind,
            fields: fields.into_boxed_slice(),
            storage_ready: false,
        }))
    }
}

impl Selection {
    pub(super) fn select_async_drop_components(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        (def, signature): (DefId, TypeId),
        frame: TypeId,
    ) -> Result<()> {
        let Some(mut components) = checker
            .typed
            .types
            .async_drop_components
            .as_ref()
            .and_then(|plans| plans.get(&frame))
            .cloned()
        else {
            return Ok(());
        };
        for field in &mut components.fields {
            if let Some(child) = field.child {
                let signature =
                    Self::async_drop_child_signature(&mut checker.typed.types, signature, child);
                let types = &mut checker.typed.types;
                let arguments = types.arguments.intern(&[child.into()]);
                let item = types.intern(Shape::Item(def, signature, arguments, List::EMPTY));
                checker.prepare_applications()?;
                self.select_async_drop_poll(
                    checker,
                    site,
                    (def, item, signature),
                    (child, field.target),
                )?;
                field.resume = Some((self.instances.symbols[&item], signature));
            }
            if checker.typed.types.storage_needs_drop(field.target) {
                self.cleanups
                    .get_or_insert_with(|| Box::new(ir::CleanupDemand::new(&checker.typed, true)));
                field.sync = self.callable_storage_recipe(checker, site, field.target, false)?;
            }
        }
        checker
            .typed
            .types
            .async_drop_components
            .as_mut()
            .ok_or(Missing("async drop components"))?
            .insert(frame, components);
        Ok(())
    }
}
