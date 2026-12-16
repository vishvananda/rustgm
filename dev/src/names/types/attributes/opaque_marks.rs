use super::{Attributes, DefId, Graph, HashMap, OpaqueId, Site, TypedCrate};
use crate::names::types::regions::Predicate;
use std::collections::VecDeque;

pub(super) struct Marks {
    traits: HashMap<DefId, (u32, Site)>,
    declarations: HashMap<OpaqueId, Option<Site>>,
}

impl Attributes {
    pub(super) fn opaque_discard_mark(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        id: OpaqueId,
    ) -> Option<Site> {
        let marks = self
            .opaque_marks
            .get_or_insert_with(|| Box::new(Marks::new(graph, typed, &self.type_marks)));
        *marks.declarations.entry(id).or_insert_with(|| {
            let declaration = typed.opaque_returns.as_ref()?.get(id);
            declaration
                .bounds
                .iter()
                .rev()
                .filter_map(|&(_, predicate)| match predicate {
                    Predicate::Trait(goal) if goal.subject == declaration.application => {
                        marks.traits.get(&goal.definition)
                    }
                    _ => None,
                })
                .min_by_key(|&&(distance, _)| distance)
                .map(|&(_, site)| site)
        })
    }
}

impl Marks {
    fn new(graph: &Graph, typed: &TypedCrate, type_marks: &HashMap<Site, String>) -> Self {
        let mut traits = HashMap::default();
        let mut queue = VecDeque::new();
        for &def in typed.traits.identities.keys() {
            if let Some(source) = graph
                .def(def)
                .site
                .filter(|site| type_marks.contains_key(site))
            {
                traits.insert(def, (0, source));
                queue.push_back(def);
            }
        }
        let supers = &typed.traits.supertraits;
        let mut dependents = HashMap::<DefId, Vec<DefId>>::default();
        for (&dependent, parents) in supers {
            for &(_, goal) in parents {
                dependents
                    .entry(goal.definition)
                    .or_default()
                    .push(dependent);
            }
        }
        while let Some(parent) = queue.pop_front() {
            let (distance, parent_source) = traits[&parent];
            for &dependent in dependents.get(&parent).into_iter().flatten() {
                if traits.contains_key(&dependent) {
                    continue;
                }
                // All parents at this distance are already discovered. The
                // last written supertrait wins among equally near marks.
                let source = supers[&dependent]
                    .iter()
                    .rev()
                    .find_map(|&(_, goal)| {
                        traits
                            .get(&goal.definition)
                            .copied()
                            .filter(|&(depth, _)| depth == distance)
                    })
                    .map_or(parent_source, |(_, source)| source);
                traits.insert(dependent, (distance + 1, source));
                queue.push_back(dependent);
            }
        }
        Self {
            traits,
            declarations: HashMap::default(),
        }
    }
}
