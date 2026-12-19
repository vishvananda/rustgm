use super::{Access, DefId, Graph, HashMap, Import, ScopeId, VecDeque};

type Key = (ScopeId, DefId, u32);

impl Graph {
    pub(in crate::names) fn anonymous_types(&self) -> &[(ScopeId, DefId, Access)] {
        self.anonymous_types
            .get_or_init(|| self.collect_anonymous_types())
    }

    fn collect_anonymous_types(&self) -> Box<[(ScopeId, DefId, Access)]> {
        let mut bindings = HashMap::default();
        let mut pending = VecDeque::new();
        // A dependency module's published unnamed re-export is public and has
        // no hygiene context. Only a glob of that module propagates it.
        for &(scope, def) in &self.imported_anonymous_types {
            self.retain_anonymous_type(
                &mut bindings,
                &mut pending,
                (scope, def, 0),
                Access::PUBLIC,
            );
        }
        for import in &self.imports {
            if let Some(binding) = import.anonymous_type() {
                self.retain_anonymous_type(
                    &mut bindings,
                    &mut pending,
                    (import.scope, binding.def, import.binding_context),
                    binding.access,
                );
            }
        }
        if pending.is_empty() {
            return Box::new([]);
        }

        // The resolved glob graph already accounts for aliases and module lookup.
        // Walk its reverse edges only for scopes that acquire an unnamed binding.
        let mut users = HashMap::<ScopeId, Vec<&Import>>::default();
        for import in &self.imports {
            if let Some(source) = import.glob_scope {
                users.entry(source).or_default().push(import);
            }
        }
        while let Some((key @ (scope, def, context), access)) = pending.pop_front() {
            if bindings[&key] != access {
                continue;
            }
            for import in users.get(&scope).into_iter().flatten() {
                if (context == 0 || context == import.context)
                    && self.allows(access, self.scope(import.scope).module)
                {
                    self.retain_anonymous_type(
                        &mut bindings,
                        &mut pending,
                        (import.scope, def, import.binding_context),
                        self.narrower_access(import.access, access),
                    );
                }
            }
        }
        let mut rows: Vec<_> = bindings
            .into_iter()
            .map(|((scope, def, _), access)| (scope, def, access))
            .collect();
        rows.sort_unstable_by_key(|&(scope, def, access)| (scope, def, access.0));
        rows.dedup();
        rows.into_boxed_slice()
    }

    fn retain_anonymous_type(
        &self,
        bindings: &mut HashMap<Key, Access>,
        pending: &mut VecDeque<(Key, Access)>,
        key: Key,
        access: Access,
    ) {
        match bindings.entry(key) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(access);
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                // Each access reaches the destination module, so their visibility
                // ranges are nested. Only a new or wider contribution adds work.
                let previous = *entry.get();
                if previous == access || self.narrower_access(previous, access) != previous {
                    return;
                }
                entry.insert(access);
            }
        }
        pending.push_back((key, access));
    }
}
