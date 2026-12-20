use crate::fasthash::HashMap;
use crate::source::Missing;
use std::collections::BTreeMap;

use crate::names::{Access, Binding, DefId, Graph, ImportId, Origin};

#[derive(Default)]
pub(super) enum Globs {
    #[default]
    Empty,
    One(Binding),
    Many(Box<Contributions>),
}

impl Globs {
    pub(super) fn any(&self, predicate: impl FnMut(&Binding) -> bool) -> bool {
        match self {
            Self::Empty => false,
            Self::One(binding) => std::iter::once(binding).any(predicate),
            Self::Many(values) => values.ordered.values().any(predicate),
        }
    }

    pub(super) fn get(&self, id: ImportId) -> Option<Binding> {
        match self {
            Self::One(binding) if binding.origin == Origin::Glob(id) => Some(*binding),
            Self::Empty | Self::One(_) => None,
            Self::Many(values) => values.by_import.get(&id).map(|index| values.ordered[index]),
        }
    }

    pub(super) fn set(
        &mut self,
        graph: &Graph,
        id: ImportId,
        value: Option<Binding>,
    ) -> Result<bool, Missing> {
        if self.get(id) == value {
            return Ok(false);
        }
        match self {
            Self::Empty => *self = Self::One(value.ok_or(Missing("glob binding"))?),
            Self::One(binding) if binding.origin == Origin::Glob(id) => {
                *self = value.map_or(Self::Empty, Self::One);
            }
            Self::One(binding) => {
                let Origin::Glob(first) = binding.origin else {
                    unreachable!()
                };
                let mut values = Box::<Contributions>::default();
                values.set(graph, first, Some(*binding))?;
                values.set(graph, id, value)?;
                *self = Self::Many(values);
            }
            Self::Many(values) => {
                values.set(graph, id, value)?;
                if values.ordered.len() < 2 {
                    *self = values
                        .ordered
                        .first_key_value()
                        .map_or(Self::Empty, |(_, binding)| Self::One(*binding));
                }
            }
        }
        Ok(true)
    }

    pub(super) fn selected(&self, graph: &Graph) -> Option<Binding> {
        match self {
            Self::Empty => None,
            Self::One(binding) => Some(*binding),
            Self::Many(values) => {
                let mut first = *values.ordered.first_key_value()?.1;
                first.ambiguous = values.ambiguous != 0 || values.definitions.len() > 1;
                if let Some((&depth, &(_, access))) = values.definitions
                    [&graph.extern_target(first.def)]
                    .visible
                    .first_key_value()
                    && depth < access_depth(graph, first.access)
                {
                    first.access = access;
                }
                Some(first)
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Contributions {
    by_import: HashMap<ImportId, usize>,
    ordered: BTreeMap<usize, Binding>,
    definitions: HashMap<DefId, Visibility>,
    next: usize,
    ambiguous: usize,
}

#[derive(Default)]
struct Visibility {
    count: usize,
    visible: BTreeMap<u32, (usize, Access)>,
}

impl Contributions {
    // An origin keeps its arrival position on update. Counts allow a repeated
    // target to keep one identity and resolve ambiguity or visibility changes
    // without scanning the other origins for this name.
    fn set(&mut self, graph: &Graph, id: ImportId, value: Option<Binding>) -> Result<(), Missing> {
        let old_index = self.by_import.get(&id).copied();
        if let Some(index) = old_index {
            let old = self
                .ordered
                .remove(&index)
                .ok_or(Missing("ordered glob binding"))?;
            let target = graph.extern_target(old.def);
            let visibility = self
                .definitions
                .get_mut(&target)
                .ok_or(Missing("glob visibility"))?;
            visibility.count -= 1;
            if old.ambiguous {
                self.ambiguous -= 1;
            } else {
                let depth = access_depth(graph, old.access);
                let (count, _) = visibility
                    .visible
                    .get_mut(&depth)
                    .ok_or(Missing("glob access depth"))?;
                *count -= 1;
                if *count == 0 {
                    visibility.visible.remove(&depth);
                }
            }
            if visibility.count == 0 {
                self.definitions.remove(&target);
            }
        }
        if let Some(binding) = value {
            let index = old_index.unwrap_or_else(|| {
                let index = self.next;
                self.next += 1;
                self.by_import.insert(id, index);
                index
            });
            self.ordered.insert(index, binding);
            // Keep the selected binding for access and diagnostics, but
            // group its visibility and ambiguity by the referenced item.
            let target = graph.extern_target(binding.def);
            let visibility = self.definitions.entry(target).or_default();
            visibility.count += 1;
            if binding.ambiguous {
                self.ambiguous += 1;
            } else {
                let depth = access_depth(graph, binding.access);
                visibility
                    .visible
                    .entry(depth)
                    .or_insert((0, binding.access))
                    .0 += 1;
            }
        } else {
            self.by_import.remove(&id);
        }
        Ok(())
    }
}

fn access_depth(graph: &Graph, access: Access) -> u32 {
    access
        .0
        .map_or(0, |module| graph.modules.get(module).depth + 1)
}
