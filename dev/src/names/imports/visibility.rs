use super::{
    Access, Binding, Candidates, Graph, HashMap, HashSet, ImportId, Key, NameId, Namespace, Origin,
    ROOT_SCOPE, Site,
};

pub(super) fn hidden_glob_reexports(
    graph: &Graph,
    candidates: &HashMap<Key, Candidates>,
) -> Vec<(Site, Namespace)> {
    let mut shadows = Vec::new();
    for (&key, sources) in candidates {
        if !matches!(key.namespace, Namespace::Type | Namespace::Value) {
            continue;
        }
        let Some(winner) = graph.binding(key).filter(|binding| {
            !binding.ambiguous
                && binding.access != Access::PUBLIC
                && !matches!(binding.origin, Origin::Glob(_))
        }) else {
            continue;
        };
        if sources.globs.any(public_contribution) {
            let site = match winner.origin {
                Origin::Direct => graph.def(winner.def).site,
                Origin::Import(id) => Some(graph.imports[id.index()].site),
                Origin::Glob(_) => unreachable!(),
            };
            if let Some(site) = site {
                shadows.push((site, key.namespace, &sources.globs));
            }
        }
    }
    if shadows.is_empty() {
        return Vec::new();
    }

    let exposed = exposed_globs(graph);
    let mut events: Vec<_> = shadows
        .into_iter()
        .filter(|&(_, _, globs)| {
            globs.any(|binding| {
                public_contribution(binding)
                    && matches!(binding.origin, Origin::Glob(id) if exposed.contains(&id))
            })
        })
        .map(|(site, namespace, ..)| (site, namespace))
        .collect();
    events.sort_unstable_by_key(|&(site, namespace)| {
        (
            site.file.index(),
            graph.modules.file(site.file).span(site.node).start,
            namespace as u8,
            site.node.index(),
        )
    });
    events.dedup();
    events
}

fn public_contribution(binding: &Binding) -> bool {
    !binding.ambiguous && binding.access == Access::PUBLIC
}

fn exposed_globs(graph: &Graph) -> HashSet<ImportId> {
    let mut exposed = HashSet::default();
    let mut scopes = HashSet::default();
    let mut imports = HashSet::default();
    let mut pending = vec![ROOT_SCOPE];
    while let Some(scope) = pending.pop() {
        if !scopes.insert(scope) {
            continue;
        }
        let mut next = graph.scope(scope).first;
        while let Some(slot) = next {
            let slot = &graph.slots[slot.index()];
            next = slot.next;
            let Some(binding) = slot
                .binding
                .filter(|binding| binding.access == Access::PUBLIC && !binding.ambiguous)
            else {
                continue;
            };
            pending.extend(graph.def(binding.def).members);
            trace_origin(graph, slot.key, binding.origin, &mut imports, &mut exposed);
        }
    }
    exposed
}

fn trace_origin(
    graph: &Graph,
    mut key: Key,
    mut origin: Origin,
    visited: &mut HashSet<(ImportId, NameId, Namespace)>,
    exposed: &mut HashSet<ImportId>,
) {
    loop {
        match origin {
            Origin::Direct => return,
            Origin::Import(id) => {
                if !visited.insert((id, key.name, key.namespace)) {
                    return;
                }
                let import = &graph.imports[id.index()];
                let Some(target) = import.targets[key.namespace as usize] else {
                    return;
                };
                if let Some(&name) = graph.import_paths[import.path.clone()].last() {
                    key.name = name;
                }
                origin = target.origin;
            }
            Origin::Glob(id) => {
                if !visited.insert((id, key.name, key.namespace)) {
                    return;
                }
                exposed.insert(id);
                let import = &graph.imports[id.index()];
                let Some(scope) = import.glob_scope else {
                    return;
                };
                key.scope = scope;
                key.context = import.context;
                let Some(source) = graph
                    .binding(key)
                    .or_else(|| graph.binding(Key { context: 0, ..key }))
                else {
                    return;
                };
                origin = source.origin;
            }
        }
    }
}
