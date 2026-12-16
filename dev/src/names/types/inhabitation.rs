use super::store::{Shape, array_length};
use super::{Graph, HashMap, TypeId, TypedCrate};

#[derive(Default)]
pub(super) struct Inhabitation {
    cache: HashMap<(crate::names::ModuleId, TypeId), bool>,
    work: Vec<(TypeId, bool)>,
}

impl Inhabitation {
    pub(super) fn contains(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        module: crate::names::ModuleId,
        ty: TypeId,
    ) -> bool {
        self.try_contains(graph, typed, module, ty, |_| {
            Ok::<(), std::convert::Infallible>(())
        })
        .unwrap()
    }

    pub(super) fn try_contains<E>(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        module: crate::names::ModuleId,
        ty: TypeId,
        mut charge: impl FnMut(usize) -> std::result::Result<(), E>,
    ) -> std::result::Result<bool, E> {
        // Reserve work before scheduling visits. Only complete facts enter
        // the cache, so a limited query can discard its unfinished stack.
        self.work.clear();
        charge(1)?;
        self.work.push((ty, false));
        while let Some((ty, complete)) = self.work.pop() {
            let key = (module, ty);
            if self.cache.contains_key(&key) {
                continue;
            }
            let inhabited = match typed.types.get(ty) {
                Shape::Never => false,
                Shape::Tuple(list) => {
                    let fields = typed.types.lists.get(list);
                    if complete {
                        fields.iter().all(|&ty| self.cache[&(module, ty)])
                    } else {
                        charge(1 + fields.len())?;
                        self.work.push((ty, true));
                        self.work.extend(fields.iter().map(|&ty| (ty, false)));
                        continue;
                    }
                }
                Shape::Array(element, length) if array_length(length) != 0 => {
                    if let Some(&inhabited) = self.cache.get(&(module, element)) {
                        inhabited
                    } else {
                        charge(2)?;
                        self.work.extend([(ty, true), (element, false)]);
                        continue;
                    }
                }
                Shape::Aggregate(_, id, _, _)
                    if typed.aggregates.nominals[id as usize].is_union
                        || typed.aggregates.nominals[id as usize]
                            .variants_info
                            .open_enum
                        || typed.aggregates.nominals[id as usize]
                            .variants_info
                            .fieldless
                            && !typed.aggregates.variants(id).is_empty() =>
                {
                    // Declared fieldless variants and future variants can be inhabited.
                    charge(1)?;
                    true
                }
                Shape::Aggregate(_, id, _, _) => {
                    let variants = typed.aggregates.variants(id);
                    if complete {
                        variants.iter().any(|variant| {
                            variant.fields.clone().all(|field| {
                                let access = typed.aggregates.fields[field as usize].access;
                                !graph.allows(access, module)
                                    || self.cache[&(module, typed.aggregates.field_type(ty, field))]
                            })
                        })
                    } else {
                        charge(1)?;
                        self.work.push((ty, true));
                        for field in variants.iter().flat_map(|v| v.fields.clone()) {
                            charge(1)?;
                            if graph.allows(typed.aggregates.fields[field as usize].access, module)
                            {
                                self.work
                                    .push((typed.aggregates.field_type(ty, field), false));
                            }
                        }
                        continue;
                    }
                }
                _ => true,
            };
            self.cache.insert(key, inhabited);
        }
        Ok(self.cache[&(module, ty)])
    }
}
