use super::{
    Data, HashMap, HashSet, LocationRoot, PointerAddress, Sequence, Shape, Site, TypeId,
    TypedCrate, TypedValue, Value,
};

#[derive(Default)]
pub(in crate::names::types) struct RuntimeTables {
    seen: HashSet<(TypeId, Value)>,
    references: HashSet<u32>,
    pending: Vec<TypedValue>,
    inline: Option<HashMap<Site, Vec<(Site, TypedValue)>>>,
}

impl RuntimeTables {
    pub(in crate::names::types) fn body_inline(
        &mut self,
        typed: &TypedCrate,
        data: &Data,
        body: Site,
    ) -> Vec<(Site, TypedValue)> {
        self.inline
            .get_or_insert_with(|| {
                let sources = typed.inline_constants.as_ref().unwrap();
                let mut bodies = HashMap::<_, Vec<_>>::default();
                for entry in &data.inline {
                    if let Some(value) = entry.value() {
                        bodies
                            .entry(sources[&entry.source].owner)
                            .or_default()
                            .push((
                                entry.source,
                                TypedValue {
                                    ty: entry.ty,
                                    value,
                                },
                            ));
                    }
                }
                bodies
            })
            .remove(&body)
            .unwrap_or_default()
    }

    pub(in crate::names::types) fn collect(
        &mut self,
        typed: &TypedCrate,
        data: &Data,
        root: TypedValue,
    ) -> Vec<(TypeId, TypeId)> {
        let mut tables = Vec::new();
        self.pending.push(root);
        let types = &typed.types;
        while let Some(TypedValue { ty, value }) = self.pending.pop() {
            if !matches!(
                value,
                Value::Reference(_) | Value::Pointer(_) | Value::Product(_) | Value::Image(_)
            ) || !self.seen.insert((ty, value))
            {
                continue;
            }
            let pointee = match types.get(ty) {
                Shape::Pointer(_, pointee) | Shape::Reference(_, _, pointee)
                    if !types.sized(pointee) =>
                {
                    typed
                        .aggregates
                        .terminal_storage(types, pointee)
                        .filter(|&tail| matches!(types.get(tail), Shape::Object(..)))
                        .map(|tail| (pointee, tail))
                }
                _ => None,
            };
            match value {
                Value::Reference(id) => {
                    if let Some((pointee, object)) = pointee
                        && let Some(from) = data.products.referent(id).ty
                        && let Some(concrete) =
                            typed.aggregates.object_storage_source(types, from, pointee)
                    {
                        tables.push((concrete, object));
                    }
                    self.referent(data, id);
                }
                Value::Pointer(id) => {
                    let pointer = data.pointer(id);
                    if let PointerAddress::Vtable { concrete, object } = pointer.address {
                        tables.push((concrete, object));
                    }
                    if let Some((_, object)) = pointee {
                        tables.push((TypeId::new(pointer.metadata as usize), object));
                    }
                    if let Some(id) = pointer.address.referent() {
                        self.referent(data, id);
                    }
                }
                Value::Image(id) => self.pending.extend(
                    data.image(id)
                        .relocations()
                        .map(|(_, _, ty, value)| TypedValue { ty, value }),
                ),
                Value::Product(id) => self.product(typed, data, ty, id),
                _ => unreachable!(),
            }
        }
        tables
    }

    fn referent(&mut self, data: &Data, mut id: u32) {
        while self.references.insert(id) {
            let place = data.products.referent(id);
            match place.origin.map(|path| data.products.location(path).root) {
                Some(LocationRoot::Static(index)) => {
                    self.pending.push(data.named[index as usize].value);
                }
                Some(LocationRoot::Referent(root)) if root != id => {
                    id = root;
                    continue;
                }
                Some(LocationRoot::ImportedStatic(_) | LocationRoot::Local(_)) => {}
                _ => {
                    if let Some(ty) = place.ty {
                        self.pending.push(TypedValue {
                            ty,
                            value: place.value,
                        });
                    }
                }
            }
            break;
        }
    }

    fn product(&mut self, typed: &TypedCrate, data: &Data, ty: TypeId, id: u32) {
        let (variant, sequence) = data.product(id);
        let types = &typed.types;
        let aggregates = &typed.aggregates;
        match sequence {
            Sequence::Fields(fields) => {
                let shape = types.get(ty);
                for (index, &value) in fields.iter().enumerate().rev() {
                    let ty = match shape {
                        Shape::Tuple(items) => types.lists.get(items)[index],
                        Shape::Array(element, _) => element,
                        Shape::Aggregate(..) => {
                            let start = aggregates.variants[variant.unwrap() as usize].fields.start;
                            aggregates.field_type(ty, start + index as u32)
                        }
                        _ => unreachable!(),
                    };
                    self.pending.push(TypedValue { ty, value });
                }
            }
            Sequence::Repeat(value, length) if length != 0 => {
                let Shape::Array(ty, _) = types.get(ty) else {
                    unreachable!();
                };
                self.pending.push(TypedValue { ty, value });
            }
            Sequence::Union(field, value) => self.pending.push(TypedValue {
                ty: aggregates.field_type(ty, field),
                value,
            }),
            Sequence::Repeat(..) => {}
        }
    }
}
