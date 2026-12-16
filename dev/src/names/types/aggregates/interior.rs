use super::store::array_length;
use super::{Aggregates, HashMap, Shape, TypeId, Types, layout};

impl Aggregates {
    pub(in crate::names::types) fn has_interior_mutability_marker(&self) -> bool {
        self.atomic_nominal.is_some() || self.unsafe_cell.is_some()
    }
}

#[derive(Default)]
pub(in crate::names::types) struct InteriorMutability {
    complete: HashMap<TypeId, bool>,
    work: Vec<(TypeId, usize)>,
}

impl InteriorMutability {
    pub(in crate::names::types) fn contains(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        root: TypeId,
    ) -> bool {
        if !aggregates.has_interior_mutability_marker() {
            return false;
        }
        if let Some(&known) = self.complete.get(&root) {
            return known;
        }
        self.work.push((root, 0));
        while let Some(&mut (ty, ref mut index)) = self.work.last_mut() {
            if matches!(types.get(ty), Shape::Aggregate(def, nominal, ..)
                if aggregates.unsafe_cell == Some(def)
                    || aggregates.atomic_nominal.is_some_and(|atomic| nominal + 1 == atomic.get()))
            {
                self.complete.insert(ty, true);
            } else if let Some(child) = layout::dependency(types, aggregates, ty, *index)
                && !matches!(types.get(ty), Shape::Array(_, length) if array_length(length) == 0)
            {
                match self.complete.get(&child) {
                    Some(true) => {
                        self.complete.insert(ty, true);
                    }
                    Some(false) => {
                        *index += 1;
                        continue;
                    }
                    None => {
                        self.work.push((child, 0));
                        continue;
                    }
                }
            } else {
                self.complete.insert(ty, false);
            }
            self.work.pop();
        }
        self.complete[&root]
    }
}
