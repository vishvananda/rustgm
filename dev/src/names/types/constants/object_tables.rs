use super::{
    Data, HashMap, HashSet, LocationRoot, Missing, PointerAddress, Result, Sequence, Shape, Site,
    TypeId, TypedCrate, TypedValue, Value,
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
    ) -> Result<Vec<(Site, TypedValue)>> {
        let bodies = if let Some(bodies) = &mut self.inline {
            bodies
        } else {
            let mut bodies = HashMap::<_, Vec<_>>::default();
            for entry in &data.inline {
                if let Some(value) = entry.value() {
                    bodies
                        .entry(typed.inline_owner(entry.source)?)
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
            self.inline.insert(bodies)
        };
        Ok(bodies.remove(&body).unwrap_or_default())
    }

    pub(in crate::names::types) fn collect(
        &mut self,
        typed: &TypedCrate,
        data: &Data,
        root: TypedValue,
    ) -> Result<Vec<(TypeId, TypeId)>> {
        let mut tables = Vec::new();
        self.pending.push(root);
        let store = &typed.types;
        while let Some(TypedValue { ty, value }) = self.pending.pop() {
            if !may_reference_table(value) || !self.seen.insert((ty, value)) {
                continue;
            }
            let target = match store.get(ty) {
                Shape::Pointer(_, target) | Shape::Reference(_, _, target)
                    if !store.sized(target) =>
                {
                    typed
                        .aggregates
                        .terminal_storage(store, target)
                        .filter(|&tail| matches!(store.get(tail), Shape::Object(..)))
                        .map(|tail| (target, tail))
                }
                _ => None,
            };
            match value {
                Value::Reference(id) => {
                    if let Some((target, object)) = target
                        && let Some(from) = data.products.referent(id).ty
                        && let Some(concrete) =
                            typed.aggregates.object_storage_source(store, from, target)
                    {
                        tables.push((concrete, object));
                    }
                    self.referent(data, id);
                }
                Value::Pointer(id) => {
                    let pointer = data.pointer(id);
                    if let PointerAddress::Vtable { concrete, object } = pointer.address {
                        tables.push((concrete, object));
                    } else if let Some((_, object)) = target {
                        tables.push((TypeId::new(usize::try_from(pointer.metadata)?), object));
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
                Value::Product(id) => self.product(typed, data, ty, id)?,
                _ => unreachable!(),
            }
        }
        Ok(tables)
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

    fn product(&mut self, typed: &TypedCrate, data: &Data, ty: TypeId, id: u32) -> Result<()> {
        let (variant, sequence) = data.product(id);
        match sequence {
            Sequence::Fields(fields) => {
                for (index, &value) in fields.iter().enumerate().rev() {
                    // Do not look up the type or queue every scalar in a
                    // large product when only references can demand tables.
                    if !may_reference_table(value) {
                        continue;
                    }
                    let ty = typed
                        .constant_element_type(ty, variant, index)
                        .ok_or(Missing("constant product field"))?;
                    self.pending.push(TypedValue { ty, value });
                }
            }
            Sequence::Repeat(value, length) if length != 0 => {
                let Shape::Array(ty, _) = typed.types.get(ty) else {
                    return Err(Missing("repeated constant element type").into());
                };
                self.pending.push(TypedValue { ty, value });
            }
            Sequence::Union(field, value) => self.pending.push(TypedValue {
                ty: typed.aggregates.field_type(ty, field),
                value,
            }),
            Sequence::Repeat(..) => {}
        }
        Ok(())
    }
}

fn may_reference_table(value: Value) -> bool {
    matches!(
        value,
        Value::Reference(_) | Value::Pointer(_) | Value::Product(_) | Value::Image(_)
    )
}
