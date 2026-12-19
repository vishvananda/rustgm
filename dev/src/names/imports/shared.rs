//! A private glob of a sealed metadata module can share its provider's
//! namespace. Only import paths and implicitly visible traits need eager
//! binding slots. Ordinary references consult the provider after the
//! import worklist has settled explicit imports and their shadowing.

use super::{
    Access, Binding, Graph, HashMap, HashSet, ImportId, Key, Kind, Leaf, NameId, Namespace, Origin,
    ScopeId,
};
use crate::names::ScopeFlags;

#[derive(Default)]
pub(super) struct PrivateGlobs {
    destinations: HashMap<ScopeId, ImportId>,
    names: HashSet<NameId>,
    eager: HashMap<ScopeId, Vec<Key>>,
}

impl PrivateGlobs {
    pub(super) fn plan(graph: &Graph) -> Self {
        if graph.metadata.is_none() {
            return Self::default();
        }
        let mut destinations = HashMap::default();
        let mut blocked = HashSet::default();
        for (index, import) in graph.imports.iter().enumerate() {
            if !matches!(import.leaf, Leaf::Glob) {
                continue;
            }
            let module = graph.scope(import.scope).module;
            // Multiple globs can compete for the same names. A glob in a
            // descendant or a block can also forward a private contribution.
            // Keep the full worklist for every such destination.
            if import.access != Access::local(module)
                || import.context != 0
                || import.binding_context != 0
                || graph.modules.get(module).scope != Some(import.scope)
                || destinations
                    .insert(import.scope, ImportId::new(index))
                    .is_some()
            {
                blocked.insert(module);
            }
            let mut parent = graph.modules.get(module).parent;
            while let Some(module) = parent {
                if !blocked.insert(module) {
                    break;
                }
                parent = graph.modules.get(module).parent;
            }
        }
        destinations.retain(|&scope, _| !blocked.contains(&graph.scope(scope).module));
        if destinations.len() < 2 {
            return Self::default();
        }
        Self {
            destinations,
            names: graph.import_paths.iter().copied().collect(),
            eager: HashMap::default(),
        }
    }

    pub(super) fn keys(
        &mut self,
        graph: &Graph,
        destination: ScopeId,
        source: ScopeId,
    ) -> Option<(&[Key], usize)> {
        if !self.destinations.contains_key(&destination)
            || !graph.scope(source).flags.has(ScopeFlags::METADATA_MODULE)
        {
            return None;
        }
        let mut scanned = 0;
        let keys = self.eager.entry(source).or_insert_with(|| {
            let mut keys = Vec::new();
            let mut next = graph.scope(source).first;
            while let Some(id) = next {
                let slot = &graph.slots[id.index()];
                next = slot.next;
                scanned += 1;
                if self.names.contains(&slot.key.name)
                    || slot.key.namespace == Namespace::Macro
                    || slot.binding.is_some_and(|binding| {
                        matches!(graph.def(binding.def).kind, Kind::Trait | Kind::TraitAlias)
                    })
                {
                    keys.push(slot.key);
                }
            }
            keys
        });
        Some((keys, scanned))
    }

    pub(super) fn publish(mut self, graph: &mut Graph) {
        self.destinations.retain(|_, id| {
            graph.imports[id.index()]
                .glob_scope
                .is_some_and(|scope| self.eager.contains_key(&scope))
        });
        if !self.destinations.is_empty() {
            graph.private_globs = Some(Box::new(self.destinations));
        }
    }
}

impl Graph {
    pub(in crate::names) fn private_glob_binding(&self, key: Key) -> Option<Binding> {
        let id = *self.private_globs.as_ref()?.get(&key.scope)?;
        if key.context != 0 {
            return None;
        }
        let import = &self.imports[id.index()];
        let binding = self.stored_binding(Key {
            scope: import.glob_scope?,
            ..key
        })?;
        (binding.access == Access::PUBLIC).then_some(Binding {
            access: import.access,
            origin: Origin::Glob(id),
            ..binding
        })
    }
}
