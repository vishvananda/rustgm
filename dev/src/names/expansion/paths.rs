use crate::fasthash::HashSet;
use crate::source::Missing;
use std::rc::Rc;

use crate::names::metadata::MacroKey;
use crate::procedural::Kind as ProcKind;
use crate::syntax::items::Visibility;

use super::{
    Access, Builtin, ExpandResult, Expanded, Graph, HashMap, Kind, MacroId, MacroKind, ModuleId,
    NameId, NodeId, ROOT, Session, Site, Snapshot, Syntax, Task, VecDeque, Work, load,
    test_attributes,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum AliasScope {
    Module(ModuleId),
    Block(u32),
    Prelude,
    Extern,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Key {
    Module(AliasScope, NameId),
    Macro(ModuleId, NameId),
    Local(u32, NameId),
    Textual(u32, NameId),
    Prelude(NameId),
    Host(AliasScope, NameId, ProcKind),
}

#[derive(Clone, Copy)]
pub(super) enum Resolved {
    Macro(MacroId),
    Pending(Key),
    Unresolved,
    Ambiguous(NameId),
}

enum ModulePath {
    Found(ModuleId),
    Imported(MacroKey),
    Pending(AliasScope, NameId, bool),
    Unresolved,
    Ambiguous(NameId),
}

#[derive(Clone, Copy)]
enum ImportKind {
    Macro { name: NameId, alias: NameId },
    Module(NameId),
    Glob,
    Prelude,
}

#[derive(Clone)]
pub(super) struct Import {
    module: ModuleId,
    kind: ImportKind,
    scope: AliasScope,
    lexical: Snapshot,
    names: Rc<[NameId]>,
    access: Access,
    absolute: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Subscription {
    scope: AliasScope,
    module: ModuleId,
    access: Access,
}

type Imported = Option<MacroId>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Member {
    Macro(NameId),
    Module(NameId),
    Host(NameId, ProcKind),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ModuleBinding {
    target: Option<ModuleTarget>,
    access: Access,
}

#[derive(Clone, Copy)]
struct HostBinding {
    target: Option<MacroId>,
    access: Access,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModuleTarget {
    Local(ModuleId),
    Imported(usize),
}

#[derive(Default)]
pub(super) struct Paths {
    has_self_alias: bool,
    extern_libraries: HashMap<(AliasScope, NameId), NameId>,
    modules: HashMap<(AliasScope, NameId), ModuleBinding>,
    module_globs: HashMap<(AliasScope, NameId), ModuleBinding>,
    imported_modules: Vec<MacroKey>,
    imported_module_ids: HashMap<MacroKey, usize>,
    host_aliases: HashMap<(AliasScope, NameId, ProcKind, bool), HostBinding>,
    aliases: HashMap<(ModuleId, NameId), Option<MacroId>>,
    locals: HashMap<(u32, NameId), Option<MacroId>>,
    local_alias_names: HashSet<NameId>,
    exports: HashMap<NameId, Option<MacroId>>,
    globs: HashMap<(AliasScope, NameId), Imported>,
    access: HashMap<(ModuleId, NameId), Access>,
    members: HashMap<ModuleId, Vec<Member>>,
    indexed: HashSet<(ModuleId, Member)>,
    subscriptions: HashMap<ModuleId, Vec<Subscription>>,
    subscribed: HashSet<(ModuleId, Subscription)>,
    waiting: Vec<Option<Task>>,
    tasks: HashMap<Key, Vec<usize>>,
    imports: HashMap<Key, Vec<Import>>,
}

impl Paths {
    fn host_binding(&self, scope: AliasScope, name: NameId, kind: ProcKind) -> Option<HostBinding> {
        self.host_aliases
            .get(&(scope, name, kind, false))
            .or_else(|| self.host_aliases.get(&(scope, name, kind, true)))
            .copied()
    }

    fn bind_host(
        &mut self,
        scope: AliasScope,
        name: NameId,
        kind: ProcKind,
        glob: bool,
        binding: HostBinding,
        ready: &mut VecDeque<Work>,
    ) {
        use std::collections::hash_map::Entry;
        match self.host_aliases.entry((scope, name, kind, glob)) {
            Entry::Vacant(entry) => {
                entry.insert(binding);
            }
            Entry::Occupied(mut entry)
                if entry.get().target.is_some() && entry.get().target != binding.target =>
            {
                entry.get_mut().target = None;
            }
            Entry::Occupied(_) => return,
        }
        self.wake(Key::Host(scope, name, kind), ready);
        if let AliasScope::Module(module) = scope {
            self.publish(module, Member::Host(name, kind), ready);
        }
    }

    pub(super) fn unmet(&self) -> impl Iterator<Item = Task> + '_ {
        self.waiting.iter().copied().flatten()
    }

    pub(super) fn bind_module(
        &mut self,
        scope: AliasScope,
        name: NameId,
        binding: (ModuleId, Access),
        ready: &mut VecDeque<Work>,
    ) {
        let (target, access) = binding;
        self.bind_module_target(scope, name, ModuleTarget::Local(target), access, ready);
    }

    fn bind_module_target(
        &mut self,
        scope: AliasScope,
        name: NameId,
        target: ModuleTarget,
        access: Access,
        ready: &mut VecDeque<Work>,
    ) {
        if Self::add_module(&mut self.modules, scope, name, Some(target), access) {
            self.publish_module(scope, name, ready);
        }
    }

    fn bind_imported_module(
        &mut self,
        scope: AliasScope,
        name: NameId,
        target: MacroKey,
        access: Access,
        ready: &mut VecDeque<Work>,
    ) {
        let target = self.imported_module(target);
        self.bind_module_target(scope, name, target, access, ready);
    }

    fn imported_module(&mut self, target: MacroKey) -> ModuleTarget {
        let id = *self.imported_module_ids.entry(target).or_insert_with(|| {
            let id = self.imported_modules.len();
            self.imported_modules.push(target);
            id
        });
        ModuleTarget::Imported(id)
    }

    fn add_module(
        bindings: &mut HashMap<(AliasScope, NameId), ModuleBinding>,
        scope: AliasScope,
        name: NameId,
        target: Option<ModuleTarget>,
        access: Access,
    ) -> bool {
        use std::collections::hash_map::Entry;
        match bindings.entry((scope, name)) {
            Entry::Vacant(entry) => {
                entry.insert(ModuleBinding { target, access });
                true
            }
            Entry::Occupied(mut entry)
                if entry.get().target.is_some() && entry.get().target != target =>
            {
                entry.get_mut().target = None;
                true
            }
            Entry::Occupied(_) => false,
        }
    }

    fn publish_module(&mut self, scope: AliasScope, name: NameId, ready: &mut VecDeque<Work>) {
        self.wake(Key::Module(scope, name), ready);
        if let AliasScope::Module(module) = scope {
            self.publish(module, Member::Module(name), ready);
        }
    }

    pub(super) fn export(&mut self, name: NameId, selected: MacroId, ready: &mut VecDeque<Work>) {
        if Self::add(&mut self.exports, name, Some(selected)) {
            self.access.insert((ROOT, name), Access::PUBLIC);
            self.publish_macro(ROOT, name, ready);
        }
    }

    fn bind(
        &mut self,
        scope: AliasScope,
        name: NameId,
        selected: MacroId,
        access: Access,
        ready: &mut VecDeque<Work>,
    ) {
        match scope {
            AliasScope::Module(module) => {
                if Self::add(&mut self.aliases, (module, name), Some(selected)) {
                    self.access.entry((module, name)).or_insert(access);
                    self.publish_macro(module, name, ready);
                }
            }
            AliasScope::Block(scope) => {
                if Self::add(&mut self.locals, (scope, name), Some(selected)) {
                    self.local_alias_names.insert(name);
                    self.wake(Key::Local(scope, name), ready);
                }
            }
            AliasScope::Prelude | AliasScope::Extern => {
                unreachable!("macro aliases need an item scope")
            }
        }
    }

    fn add<K: Eq + std::hash::Hash>(
        bindings: &mut HashMap<K, Imported>,
        key: K,
        target: Imported,
    ) -> bool {
        use std::collections::hash_map::Entry;
        match bindings.entry(key) {
            Entry::Vacant(slot) => {
                slot.insert(target);
                true
            }
            Entry::Occupied(mut slot) if slot.get().is_some() && *slot.get() != target => {
                slot.insert(None);
                true
            }
            Entry::Occupied(_) => false,
        }
    }

    fn publish_macro(&mut self, module: ModuleId, name: NameId, ready: &mut VecDeque<Work>) {
        self.wake(Key::Macro(module, name), ready);
        self.publish(module, Member::Macro(name), ready);
    }

    fn publish(&mut self, module: ModuleId, member: Member, ready: &mut VecDeque<Work>) {
        if self.indexed.insert((module, member)) {
            self.members.entry(module).or_default().push(member);
        }
        if let Some(subscriptions) = self.subscriptions.get(&module) {
            ready.extend(
                subscriptions
                    .iter()
                    .map(|&subscription| Work::Glob(subscription, module, member)),
            );
        }
    }

    fn glob(&mut self, source: ModuleId, import: &Import, ready: &mut VecDeque<Work>) {
        if import.scope == AliasScope::Module(source) {
            return;
        }
        let subscription = Subscription {
            scope: import.scope,
            module: import.module,
            access: import.access,
        };
        if !self.subscribed.insert((source, subscription)) {
            return;
        }
        self.subscriptions
            .entry(source)
            .or_default()
            .push(subscription);
        if let Some(members) = self.members.get(&source) {
            ready.extend(
                members
                    .iter()
                    .map(|&member| Work::Glob(subscription, source, member)),
            );
        }
    }

    pub(super) fn wake(&mut self, key: Key, ready: &mut VecDeque<Work>) {
        if let Some(imports) = self.imports.remove(&key) {
            ready.extend(imports.into_iter().map(Work::Import));
        }
        if let Some(tasks) = self.tasks.remove(&key) {
            ready.extend(
                tasks
                    .into_iter()
                    .filter_map(|id| self.waiting[id].take())
                    .map(Work::Deferred),
            );
        }
    }

    pub(super) fn delay(&mut self, task: Task, keys: impl IntoIterator<Item = Key>) {
        let id = self.waiting.len();
        self.waiting.push(Some(task));
        for key in keys {
            self.tasks.entry(key).or_default().push(id);
        }
    }

    pub(super) fn local_name(
        &self,
        mut scopes: impl Iterator<Item = u32>,
        name: NameId,
    ) -> Option<Resolved> {
        if self.locals.is_empty() && self.globs.is_empty() {
            return None;
        }
        scopes
            .find_map(|scope| {
                self.locals
                    .get(&(scope, name))
                    .or_else(|| self.globs.get(&(AliasScope::Block(scope), name)))
            })
            .map(|entry| entry.map_or(Resolved::Ambiguous(name), Resolved::Macro))
    }

    pub(super) fn has_local_alias(&self, name: NameId) -> bool {
        self.local_alias_names.contains(&name)
    }

    pub(super) fn name(&self, module: ModuleId, name: NameId) -> Resolved {
        let alias = self.aliases.get(&(module, name)).copied();
        let export = if module == ROOT {
            self.exports.get(&name).copied()
        } else {
            None
        };
        match (alias, export) {
            (None, None) => self
                .globs
                .get(&(AliasScope::Module(module), name))
                .map_or(Resolved::Pending(Key::Macro(module, name)), |entry| {
                    entry.map_or(Resolved::Ambiguous(name), Resolved::Macro)
                }),

            (Some(Some(id)), None) | (None, Some(Some(id))) => Resolved::Macro(id),
            (Some(Some(a)), Some(Some(b))) if a == b => Resolved::Macro(a),
            _ => Resolved::Ambiguous(name),
        }
    }

    pub(super) fn test_attribute(
        &self,
        graph: &Graph,
        expanded: &Expanded,
        module: ModuleId,
        names: &[NameId],
        scopes: impl Iterator<Item = u32>,
    ) -> Option<bool> {
        let (&name, prefixes) = names.split_last()?;
        let selected = if prefixes.is_empty() {
            self.local_name(scopes, name)
                .unwrap_or_else(|| self.name(module, name))
        } else {
            let target = match self.module_path(
                graph,
                module,
                prefixes,
                scopes,
                (false, false),
                |_, _| None,
            ) {
                ModulePath::Found(target) => target,
                ModulePath::Ambiguous(_) => return Some(false),
                ModulePath::Pending(..) | ModulePath::Unresolved | ModulePath::Imported(_) => {
                    return None;
                }
            };
            self.macro_member(graph, module, target, name)
        };
        match selected {
            Resolved::Macro(id) => Some(expanded.is_test_attribute(id)),
            Resolved::Ambiguous(_) => Some(false),
            Resolved::Pending(_) | Resolved::Unresolved => None,
        }
    }

    pub(super) fn into_test_lookup(self) -> Self {
        let Self {
            has_self_alias,
            extern_libraries,
            modules,
            module_globs,
            imported_modules,
            aliases,
            globs,
            access,
            host_aliases,
            ..
        } = self;
        Self {
            has_self_alias,
            extern_libraries,
            modules,
            module_globs,
            imported_modules,
            host_aliases,
            aliases,
            globs,
            access,
            ..Self::default()
        }
    }

    fn macro_member(
        &self,
        graph: &Graph,
        module: ModuleId,
        target: ModuleId,
        name: NameId,
    ) -> Resolved {
        if self
            .access
            .get(&(target, name))
            .is_some_and(|&access| !accessible(graph, access, module))
        {
            Resolved::Unresolved
        } else {
            self.name(target, name)
        }
    }

    fn module_binding(&self, scope: AliasScope, name: NameId) -> Option<ModuleBinding> {
        self.modules
            .get(&(scope, name))
            .or_else(|| self.module_globs.get(&(scope, name)))
            .copied()
    }

    fn module_path(
        &self,
        graph: &Graph,
        caller: ModuleId,
        names: &[NameId],
        scopes: impl Iterator<Item = u32>,
        (prelude, absolute): (bool, bool),
        imported: impl FnOnce(MacroKey, &[NameId]) -> Option<MacroKey>,
    ) -> ModulePath {
        let legacy = absolute && graph.edition() == crate::edition::Edition::E2015;
        let Some((&head, rest)) = names.split_first() else {
            return ModulePath::Found(if legacy { ROOT } else { caller });
        };
        let mut module = caller;
        let mut rest = rest;
        let mut lexical = false;
        let mut scopes = scopes;
        match graph.names.get(head) {
            // Before 2018 `::path` starts at the crate root, like
            // `crate::path`. Later it starts with a crate name.
            _ if legacy => {
                module = ROOT;
                rest = names;
            }
            _ if absolute => {
                if self.module_binding(AliasScope::Extern, head).is_none() {
                    return ModulePath::Pending(AliasScope::Extern, head, false);
                }
                module = ROOT;
            }
            "crate" => module = ROOT,
            "self" => {}
            "super" => {
                let Some(parent) = graph.modules.get(module).parent else {
                    return ModulePath::Unresolved;
                };
                module = parent;
                while let Some((&name, tail)) = rest.split_first()
                    && graph.names.get(name) == "super"
                {
                    let Some(parent) = graph.modules.get(module).parent else {
                        return ModulePath::Unresolved;
                    };
                    module = parent;
                    rest = tail;
                }
            }
            _ => {
                rest = names;
                lexical = true;
            }
        }
        for (index, &name) in rest.iter().enumerate() {
            let local = if lexical {
                scopes.find_map(|scope| self.module_binding(AliasScope::Block(scope), name))
            } else {
                None
            };
            let scope = AliasScope::Module(module);
            let binding = local
                .or_else(|| self.module_binding(scope, name))
                .or_else(|| {
                    if lexical && prelude {
                        self.module_binding(AliasScope::Prelude, name)
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    if lexical && self.has_self_alias && !graph.modules.get(caller).no_prelude {
                        self.module_binding(AliasScope::Extern, name)
                    } else {
                        None
                    }
                });
            let Some(binding) = binding else {
                return ModulePath::Pending(scope, name, lexical);
            };
            if !accessible(graph, binding.access, caller) {
                return ModulePath::Unresolved;
            }
            let Some(target) = binding.target else {
                return ModulePath::Ambiguous(name);
            };
            module = match target {
                ModuleTarget::Local(target) => target,
                ModuleTarget::Imported(target) => {
                    return imported(self.imported_modules[target], &rest[index + 1..])
                        .map_or(ModulePath::Unresolved, ModulePath::Imported);
                }
            };
            lexical = false;
        }
        ModulePath::Found(module)
    }
}

impl Session<'_> {
    pub(super) fn uses_source_prelude(&self, module: ModuleId) -> bool {
        self.expansion.source_prelude.is_some() && !self.graph.modules.get(module).no_prelude
    }

    pub(super) fn scoped_macro(
        &mut self,
        module: ModuleId,
        lexical: Snapshot,
        name: NameId,
    ) -> Resolved {
        let selected = self
            .paths
            .local_name(self.scope.local_scopes_at(lexical), name)
            .unwrap_or_else(|| self.paths.name(module, name));
        if matches!(selected, Resolved::Pending(_))
            && self.uses_source_prelude(module)
            && let Some(binding) = self.paths.globs.get(&(AliasScope::Prelude, name))
        {
            return binding.map_or(Resolved::Ambiguous(name), Resolved::Macro);
        }
        if matches!(selected, Resolved::Pending(_))
            && self.expansion.source_prelude.is_none()
            && !self.graph.modules.get(module).no_prelude
            && let Some(imported) = self.prelude_macro(name, ProcKind::Bang)
        {
            return Resolved::Macro(imported);
        }
        selected
    }

    pub(super) fn derive_macro(
        &mut self,
        module: ModuleId,
        lexical: Snapshot,
        names: &[NameId],
        absolute: bool,
    ) -> Option<MacroId> {
        if self.proc_items.is_some()
            && let Some(selected) =
                self.host_macro(module, lexical, names, absolute, ProcKind::Derive)
        {
            return Some(selected);
        }
        let (&name, prefixes) = names.split_last()?;
        let selected = if prefixes.is_empty() && !absolute {
            self.scoped_macro(module, lexical, name)
        } else if prefixes.is_empty() {
            return None;
        } else {
            match self.expansion_module_path(module, lexical, prefixes, absolute) {
                ModulePath::Found(target) => {
                    self.paths.macro_member(self.graph, module, target, name)
                }
                ModulePath::Imported(owner) => return self.metadata_module_macro(owner, name),
                ModulePath::Pending(..) => {
                    return self.external_macro(module, lexical, prefixes, name, absolute);
                }
                ModulePath::Ambiguous(_) | ModulePath::Unresolved => return None,
            }
        };
        match selected {
            Resolved::Macro(selected) if selected != test_attributes::BUILTIN_TEST => {
                Some(selected)
            }
            _ => None,
        }
    }

    pub(super) fn declare_macro_member(
        &mut self,
        site: Site,
        module: ModuleId,
        name: NameId,
        id: MacroId,
    ) {
        let file = self.graph.modules.file(site.file);
        let Syntax::Item(item, _) = file.arena.node(site.node).kind else {
            unreachable!()
        };
        let visibility = file.arena.items.records[item.0 as usize].visibility;
        let access = self.expansion_access(module, file, visibility);
        self.paths
            .bind(self.alias_scope(module), name, id, access, &mut self.ready);
    }

    pub(super) fn declare_macro_library(
        &mut self,
        module: ModuleId,
        name: NameId,
        original: NameId,
        access: Access,
    ) {
        let scope = self.alias_scope(module);
        if self
            .paths
            .extern_libraries
            .insert((scope, name), original)
            .is_none()
        {
            self.paths.wake(Key::Module(scope, name), &mut self.ready);
        }
        // The item binds the library's root like a module, so paths such as
        // `crate::alias::m`, `super::alias::m` and globs of this module reach
        // the library's exported macros.
        if let Some(krate) = self.metadata_library(self.graph.names.get(original), true) {
            self.paths.bind_imported_module(
                scope,
                name,
                MacroKey { krate, ordinal: 0 },
                access,
                &mut self.ready,
            );
        }
    }

    pub(super) fn declare_macro_self(&mut self, module: ModuleId, site: Site, name: NameId) {
        let file = self.graph.modules.file(site.file);
        let Syntax::Item(item, _) = file.arena.node(site.node).kind else {
            unreachable!()
        };
        let access = self.expansion_access(
            module,
            file,
            file.arena.items.records[item.0 as usize].visibility,
        );
        let scope = self.alias_scope(module);
        self.paths
            .bind_module(scope, name, (ROOT, access), &mut self.ready);
        if scope == AliasScope::Module(ROOT) {
            self.paths.has_self_alias = true;
            self.paths
                .bind_module(AliasScope::Extern, name, (ROOT, access), &mut self.ready);
        }
    }

    fn external_macro(
        &mut self,
        module: ModuleId,
        lexical: Snapshot,
        prefixes: &[NameId],
        name: NameId,
        absolute: bool,
    ) -> Option<MacroId> {
        let (&library, modules) = prefixes.split_first()?;
        let (library, explicit, implicit) =
            self.external_library(module, lexical, library, absolute);
        let spelling = self.graph.names.get(library);
        if let Some(krate) = self.metadata_library(spelling, explicit || implicit) {
            return self.metadata_macro(krate, modules, name);
        }
        if (explicit || implicit)
            && modules.is_empty()
            && let Some(entry) = self
                .provider
                .proc_macros()
                .and_then(|hosts| hosts.entry(spelling, self.graph.names.get(name), ProcKind::Bang))
        {
            return self.procedural_id(name, entry);
        }
        if !matches!(spelling, "core" | "std")
            || !modules.is_empty()
            || self.graph.names.get(name) != "option_env"
        {
            return None;
        }
        let implicit = implicit && (spelling == "core" || !self.graph.modules.no_std);
        (explicit || implicit).then(|| self.builtin_id(name, Builtin::OptionEnv))
    }

    fn external_host(
        &mut self,
        module: ModuleId,
        lexical: Snapshot,
        prefixes: &[NameId],
        name: NameId,
        absolute: bool,
        kind: ProcKind,
    ) -> Option<crate::procedural::EntryKey> {
        let &[library] = prefixes else {
            return None;
        };
        let (library, explicit, implicit) =
            self.external_library(module, lexical, library, absolute);
        if !explicit && !implicit {
            return None;
        }
        self.provider.proc_macros()?.entry(
            self.graph.names.get(library),
            self.graph.names.get(name),
            kind,
        )
    }

    pub(super) fn host_macro(
        &mut self,
        module: ModuleId,
        lexical: Snapshot,
        names: &[NameId],
        absolute: bool,
        kind: ProcKind,
    ) -> Option<MacroId> {
        let (&name, prefixes) = names.split_last()?;
        let preview = self.source_attribute_paths();
        let lookup = |scope| {
            self.paths
                .host_binding(scope, name, kind)
                .or_else(|| preview.and_then(|paths| paths.host_binding(scope, name, kind)))
        };
        if prefixes.is_empty() {
            if absolute {
                return None;
            }
            if let Some(binding) = self
                .scope
                .local_scopes_at(lexical)
                .find_map(|block| lookup(AliasScope::Block(block)))
                .or_else(|| lookup(AliasScope::Module(module)))
            {
                return binding.target;
            }
            return if self.graph.modules.get(module).no_prelude {
                None
            } else {
                self.prelude_macro(name, kind)
            };
        }
        let path = self.expansion_module_path(module, lexical, prefixes, absolute);
        let path = match (path, preview) {
            (ModulePath::Pending(..), Some(preview)) => preview.module_path(
                self.graph,
                module,
                prefixes,
                self.scope.local_scopes_at(lexical),
                (self.uses_source_prelude(module), absolute),
                |owner, names| self.imported_module_path(owner, names),
            ),
            (path, _) => path,
        };
        match path {
            ModulePath::Found(target) => lookup(AliasScope::Module(target))
                .filter(|binding| accessible(self.graph, binding.access, module))
                .and_then(|binding| binding.target),
            ModulePath::Imported(owner) => {
                let key = self
                    .imported
                    .paths
                    .lookup_in(owner, [], self.graph.names.get(name))?;
                self.metadata_host(key, kind)
            }
            ModulePath::Pending(..) => {
                let entry = self.external_host(module, lexical, prefixes, name, absolute, kind)?;
                self.procedural_id(name, entry)
            }
            _ => None,
        }
    }

    pub(super) fn host_dependencies(
        &self,
        task: Task,
        names: &[NameId],
        absolute: bool,
        kind: ProcKind,
        keys: &mut Vec<Key>,
    ) {
        let Some((&name, prefixes)) = names.split_last() else {
            return;
        };
        let blocks = self
            .scope
            .local_scopes_at(task.lexical)
            .map(AliasScope::Block);
        if prefixes.is_empty() {
            if !absolute {
                keys.extend(blocks.map(|scope| Key::Host(scope, name, kind)));
                keys.push(Key::Host(AliasScope::Module(task.module), name, kind));
            }
            return;
        }
        match self.expansion_module_path(task.module, task.lexical, prefixes, absolute) {
            ModulePath::Found(target) => {
                keys.push(Key::Host(AliasScope::Module(target), name, kind));
            }
            ModulePath::Pending(scope, head, lexical) => {
                keys.push(Key::Module(scope, head));
                if lexical {
                    keys.extend(blocks.map(|scope| Key::Module(scope, head)));
                    if !self.graph.modules.get(task.module).no_prelude {
                        keys.push(Key::Module(AliasScope::Extern, head));
                    }
                }
            }
            _ => {}
        }
    }

    fn external_library(
        &self,
        module: ModuleId,
        lexical: Snapshot,
        library: NameId,
        absolute: bool,
    ) -> (NameId, bool, bool) {
        let libraries = &self.paths.extern_libraries;
        let local = if absolute {
            None
        } else {
            self.scope
                .local_scopes_at(lexical)
                .find_map(|block| libraries.get(&(AliasScope::Block(block), library)))
                .or_else(|| libraries.get(&(AliasScope::Module(module), library)))
        };
        let explicit = local.or_else(|| libraries.get(&(AliasScope::Module(ROOT), library)));
        // Before 2018 `::library` reaches only items of the crate root: its
        // `extern crate` items and the injected standard library.
        let implicit = if absolute && self.graph.edition() == crate::edition::Edition::E2015 {
            let injected = if self.graph.modules.no_std {
                "core"
            } else {
                "std"
            };
            self.graph.names.get(library) == injected
        } else {
            absolute || !self.graph.modules.get(module).no_prelude
        };
        (
            explicit.copied().unwrap_or(library),
            explicit.is_some(),
            implicit,
        )
    }

    fn metadata_library(&self, spelling: &str, in_scope: bool) -> Option<usize> {
        super::imported::crate_index(spelling)
            .or_else(|| in_scope.then(|| self.imported.krate(spelling)).flatten())
    }

    pub(super) fn qualified_macro(
        &mut self,
        task: Task,
        names: &[NameId],
        absolute: bool,
    ) -> ExpandResult<()> {
        self.qualified_macro_in(task, task.module, names, absolute)
    }

    pub(super) fn qualified_macro_in(
        &mut self,
        task: Task,
        module: ModuleId,
        names: &[NameId],
        absolute: bool,
    ) -> ExpandResult<()> {
        let (&name, prefixes) = names.split_last().ok_or(Missing("qualified macro name"))?;
        let selected = match self.expansion_module_path(module, task.lexical, prefixes, absolute) {
            ModulePath::Found(target) => self.paths.macro_member(self.graph, module, target, name),
            ModulePath::Imported(owner) => self
                .metadata_module_macro(owner, name)
                .map_or(Resolved::Unresolved, Resolved::Macro),
            ModulePath::Pending(scope, head, lexical) => {
                if let Some(builtin) =
                    self.external_macro(module, task.lexical, prefixes, name, absolute)
                {
                    return self.one(task, builtin);
                }
                let blocks = self
                    .scope
                    .local_scopes_at(task.lexical)
                    .take_while(|_| lexical)
                    .map(|block| Key::Module(AliasScope::Block(block), head));
                let prelude = (lexical && self.uses_source_prelude(module))
                    .then_some(Key::Module(AliasScope::Prelude, head));
                let external = (lexical && !self.graph.modules.get(module).no_prelude)
                    .then_some(Key::Module(AliasScope::Extern, head));
                self.paths.delay(
                    task,
                    blocks
                        .chain(std::iter::once(Key::Module(scope, head)))
                        .chain(prelude)
                        .chain(external),
                );
                return Ok(());
            }
            ModulePath::Unresolved => Resolved::Unresolved,
            ModulePath::Ambiguous(name) => Resolved::Ambiguous(name),
        };
        self.path_result(task, selected)
    }

    pub(super) fn imported_test_attribute(&mut self, module: ModuleId, names: &[NameId]) -> bool {
        let Some((&name, prefixes)) = names.split_last() else {
            return false;
        };
        if prefixes.is_empty() || !self.graph.has_source_sysroot() {
            return false;
        }
        let ModulePath::Imported(owner) =
            self.expansion_module_path(module, self.scope.snapshot(), prefixes, false)
        else {
            return false;
        };
        self.metadata_module_macro(owner, name)
            .is_some_and(|id| self.expansion.is_test_attribute(id))
    }

    fn expansion_module_path(
        &self,
        module: ModuleId,
        lexical: Snapshot,
        names: &[NameId],
        absolute: bool,
    ) -> ModulePath {
        let path = self.paths.module_path(
            self.graph,
            module,
            names,
            self.scope.local_scopes_at(lexical),
            (self.uses_source_prelude(module), absolute),
            |owner, names| self.imported_module_path(owner, names),
        );
        let legacy = absolute && self.graph.edition() == crate::edition::Edition::E2015;
        if let ModulePath::Pending(scope, head, first) = path
            && (first || scope == AliasScope::Extern || legacy && scope == AliasScope::Module(ROOT))
            && let Some((&library, rest)) = names.split_first()
            && library == head
        {
            let (library, explicit, implicit) =
                self.external_library(module, lexical, library, absolute);
            let spelling = self.graph.names.get(library);
            if let Some(krate) = self.metadata_library(spelling, explicit || implicit)
                && let Some(owner) = self.imported_module_path(MacroKey { krate, ordinal: 0 }, rest)
            {
                return ModulePath::Imported(owner);
            }
        }
        path
    }

    pub(super) fn module_member(
        &mut self,
        parent: ModuleId,
        child: ModuleId,
        site: Site,
        name: NameId,
    ) {
        let file = self.graph.modules.file(site.file);
        let Syntax::Item(id, _) = file.arena.node(site.node).kind else {
            unreachable!();
        };
        let visibility = file.arena.items.records[id.0 as usize].visibility;
        let scope = self.alias_scope(parent);
        let access = self.expansion_access(parent, file, visibility);
        self.paths
            .bind_module(scope, name, (child, access), &mut self.ready);
    }

    fn alias_scope(&self, module: ModuleId) -> AliasScope {
        self.scope
            .local_scopes()
            .next()
            .map_or(AliasScope::Module(module), AliasScope::Block)
    }

    pub(super) fn expansion_access(
        &self,
        module: ModuleId,
        file: &load::File,
        visibility: Visibility,
    ) -> Access {
        match visibility {
            Visibility::Public => Access::PUBLIC,
            Visibility::Private => Access::local(module),
            Visibility::Restricted(path) => {
                let mut names = Vec::new();
                super::super::resolve::append_path(file, path, &mut names);
                let owner = match self.expansion_module_path(
                    module,
                    self.scope.snapshot(),
                    &names,
                    false,
                ) {
                    ModulePath::Found(target) => target,
                    _ => module,
                };
                Access::local(owner)
            }
        }
    }

    pub(super) fn macro_imports(
        &mut self,
        module: ModuleId,
        site: Site,
        root: NodeId,
        visibility: Visibility,
    ) {
        if self.expansion.superseded_preludes.contains(&site) {
            return;
        }
        let file = self.graph.modules.file(site.file);
        let mut bindings = Vec::new();
        import_tree(file, root, &mut Vec::new(), &mut bindings, false);
        let scope = self.alias_scope(module);
        let lexical = self.scope.snapshot();
        let access = self.expansion_access(module, file, visibility);
        if self
            .expansion
            .source_prelude
            .is_some_and(|(prelude, _)| prelude == site)
        {
            if bindings.len() == 1
                && let Some((_, None, names, absolute)) = bindings.pop()
                && scope == AliasScope::Module(ROOT)
            {
                self.solve_macro_import(Import {
                    module,
                    scope: AliasScope::Prelude,
                    lexical,
                    access,
                    absolute,
                    names: names.into(),
                    kind: ImportKind::Prelude,
                });
            }
            return;
        }
        for (leaf, mut alias, mut names, absolute) in bindings {
            let type_only = alias.is_some()
                && names.len() > 1
                && names
                    .last()
                    .is_some_and(|&name| self.graph.names.get(name) == "self");
            // Strip the `self` leaf even when it has a different alias.
            if type_only && alias == names.pop() {
                alias = names.last().copied();
            }
            if alias.is_some_and(|name| self.graph.names.get(name) == "_") {
                continue;
            }
            let mut textual = false;
            if !type_only
                && !absolute
                && let Some(alias) = alias
                && let &[name] = names.as_slice()
                && let Some(selected) = self.scope.get(name)
            {
                if let MacroKind::Declarative {
                    site: declaration, ..
                }
                | MacroKind::SourceBuiltin {
                    site: declaration, ..
                } = self.expansion.records[selected as usize].kind
                {
                    self.expansion
                        .textual_imports
                        .insert(Site { node: leaf, ..site }, declaration);
                    self.expansion
                        .macro_definitions
                        .entry(declaration)
                        .or_default();
                }
                self.paths
                    .bind(scope, alias, selected, access, &mut self.ready);
                textual = true;
            }
            let import = Import {
                module,
                scope,
                lexical,
                access,
                absolute,
                names: names.into(),
                kind: alias.map_or(ImportKind::Glob, ImportKind::Module),
            };
            if let Some(alias) = alias
                && !type_only
                && !textual
                && let Some(&name) = import.names.last()
            {
                let macro_import = Import {
                    kind: ImportKind::Macro { name, alias },
                    ..import.clone()
                };
                self.solve_macro_import(macro_import);
            }
            self.solve_macro_import(import);
        }
    }

    pub(super) fn solve_macro_import(&mut self, import: Import) {
        let prefixes = match import.kind {
            ImportKind::Macro { .. } => &import.names[..import.names.len() - 1],
            ImportKind::Module(_) | ImportKind::Glob | ImportKind::Prelude => &import.names,
        };
        let target = match self.expansion_module_path(
            import.module,
            import.lexical,
            prefixes,
            import.absolute,
        ) {
            ModulePath::Found(module) => module,
            ModulePath::Imported(owner) => {
                match import.kind {
                    ImportKind::Module(alias) => self.paths.bind_imported_module(
                        import.scope,
                        alias,
                        owner,
                        import.access,
                        &mut self.ready,
                    ),
                    ImportKind::Macro { name, alias } => {
                        if let Some(selected) = self.metadata_module_macro(owner, name) {
                            self.paths.bind(
                                import.scope,
                                alias,
                                selected,
                                import.access,
                                &mut self.ready,
                            );
                        }
                        if let Some(key) =
                            self.imported
                                .paths
                                .lookup_in(owner, [], self.graph.names.get(name))
                        {
                            self.bind_metadata_hosts(
                                import.scope,
                                alias,
                                key,
                                false,
                                import.access,
                            );
                        }
                    }
                    ImportKind::Glob => {
                        for (name, key) in self.imported.paths.glob(owner, Kind::Module) {
                            let name = self.graph.names.intern(name);
                            let target = self.paths.imported_module(key);
                            self.bind_glob_module(import.scope, name, Some(target), import.access);
                        }
                        for (name, key) in self.imported.paths.glob(owner, Kind::Macro) {
                            let name = self.graph.names.intern(name);
                            if let Some(selected) = self.register_metadata_macro(key) {
                                self.bind_glob_macro(
                                    import.scope,
                                    name,
                                    Some(selected),
                                    import.access,
                                );
                            }
                            self.bind_metadata_hosts(import.scope, name, key, true, import.access);
                        }
                    }
                    ImportKind::Prelude => {}
                }
                return;
            }
            ModulePath::Pending(scope, name, lexical) => {
                if self.import_procedural_root(&import, prefixes) {
                    return;
                }
                if let ImportKind::Macro { name, alias } = import.kind {
                    for kind in [ProcKind::Attribute, ProcKind::Derive] {
                        if let Some(entry) = self.external_host(
                            import.module,
                            import.lexical,
                            prefixes,
                            name,
                            import.absolute,
                            kind,
                        ) && let Some(selected) = self.procedural_id(name, entry)
                        {
                            self.paths.bind_host(
                                import.scope,
                                alias,
                                kind,
                                false,
                                HostBinding {
                                    target: Some(selected),
                                    access: import.access,
                                },
                                &mut self.ready,
                            );
                        }
                    }
                }
                if let ImportKind::Macro { name, alias } = import.kind
                    && let Some(builtin) = self.external_macro(
                        import.module,
                        import.lexical,
                        prefixes,
                        name,
                        import.absolute,
                    )
                {
                    self.paths
                        .bind(import.scope, alias, builtin, import.access, &mut self.ready);
                    return;
                }
                if lexical {
                    for block in self.scope.local_scopes_at(import.lexical) {
                        self.paths
                            .imports
                            .entry(Key::Module(AliasScope::Block(block), name))
                            .or_default()
                            .push(import.clone());
                    }
                    if self.uses_source_prelude(import.module)
                        && !matches!(import.kind, ImportKind::Prelude)
                    {
                        self.paths
                            .imports
                            .entry(Key::Module(AliasScope::Prelude, name))
                            .or_default()
                            .push(import.clone());
                    }
                    if !self.graph.modules.get(import.module).no_prelude {
                        self.paths
                            .imports
                            .entry(Key::Module(AliasScope::Extern, name))
                            .or_default()
                            .push(import.clone());
                    }
                }
                self.paths
                    .imports
                    .entry(Key::Module(scope, name))
                    .or_default()
                    .push(import);
                return;
            }
            ModulePath::Unresolved | ModulePath::Ambiguous(_) => return,
        };
        match import.kind {
            ImportKind::Macro { name, alias } => {
                if self.proc_items.is_some() {
                    self.import_host_members(&import, target, name, alias);
                }
                let local = (import.names.len() == 1)
                    .then(|| {
                        self.paths
                            .local_name(self.scope.local_scopes_at(import.lexical), name)
                    })
                    .flatten();
                let selected = local.unwrap_or_else(|| {
                    self.paths
                        .macro_member(self.graph, import.module, target, name)
                });
                let selected = if matches!(selected, Resolved::Pending(_))
                    && import.names.len() == 1
                    && self.options.body_attributes()
                    && self.graph.names.get(name) == "test"
                {
                    self.expansion.test_import = Some(name);
                    Resolved::Macro(super::test_attributes::BUILTIN_TEST)
                } else {
                    selected
                };
                match selected {
                    Resolved::Macro(selected) => self.paths.bind(
                        import.scope,
                        alias,
                        selected,
                        import.access,
                        &mut self.ready,
                    ),
                    Resolved::Pending(key)
                        if name != alias || import.scope != AliasScope::Module(target) =>
                    {
                        if import.names.len() == 1 {
                            for block in self.scope.local_scopes_at(import.lexical) {
                                if name != alias || import.scope != AliasScope::Block(block) {
                                    self.paths
                                        .imports
                                        .entry(Key::Local(block, name))
                                        .or_default()
                                        .push(import.clone());
                                }
                            }
                        }
                        self.paths.imports.entry(key).or_default().push(import);
                    }
                    _ => {}
                }
            }
            ImportKind::Module(alias) => self.paths.bind_module(
                import.scope,
                alias,
                (target, import.access),
                &mut self.ready,
            ),
            ImportKind::Glob => self.paths.glob(target, &import, &mut self.ready),
            ImportKind::Prelude => {
                if let Some((_, selected)) = &mut self.expansion.source_prelude {
                    *selected = Some(target);
                }
                self.paths.glob(target, &import, &mut self.ready);
            }
        }
    }

    fn import_host_members(
        &mut self,
        import: &Import,
        module: ModuleId,
        name: NameId,
        alias: NameId,
    ) {
        let scope = AliasScope::Module(module);
        for kind in [ProcKind::Attribute, ProcKind::Derive] {
            let binding = (import.names.len() == 1)
                .then(|| {
                    self.scope
                        .local_scopes_at(import.lexical)
                        .find_map(|block| {
                            self.paths
                                .host_binding(AliasScope::Block(block), name, kind)
                        })
                })
                .flatten()
                .or_else(|| self.paths.host_binding(scope, name, kind));
            if let Some(binding) = binding {
                if accessible(self.graph, binding.access, import.module) {
                    self.paths.bind_host(
                        import.scope,
                        alias,
                        kind,
                        false,
                        HostBinding {
                            access: import.access,
                            ..binding
                        },
                        &mut self.ready,
                    );
                }
            } else {
                if import.names.len() == 1 {
                    for block in self.scope.local_scopes_at(import.lexical) {
                        let block = AliasScope::Block(block);
                        if name != alias || import.scope != block {
                            self.paths
                                .imports
                                .entry(Key::Host(block, name, kind))
                                .or_default()
                                .push(import.clone());
                        }
                    }
                }
                if name != alias || import.scope != scope {
                    self.paths
                        .imports
                        .entry(Key::Host(scope, name, kind))
                        .or_default()
                        .push(import.clone());
                }
            }
        }
    }

    pub(super) fn propagate_glob(
        &mut self,
        subscription: Subscription,
        source: ModuleId,
        member: Member,
    ) {
        match member {
            Member::Host(name, kind) => {
                let Some(binding) = self
                    .paths
                    .host_binding(AliasScope::Module(source), name, kind)
                else {
                    return;
                };
                if let Some(access) = self.glob_access(subscription, binding.access) {
                    self.paths.bind_host(
                        subscription.scope,
                        name,
                        kind,
                        true,
                        HostBinding { access, ..binding },
                        &mut self.ready,
                    );
                }
            }
            Member::Macro(name) => {
                let access = self.paths.access[&(source, name)];
                let Some(access) = self.glob_access(subscription, access) else {
                    return;
                };
                let selected = match self.paths.name(source, name) {
                    Resolved::Macro(id) => Some(id),
                    Resolved::Ambiguous(_) => None,
                    _ => return,
                };
                self.bind_glob_macro(subscription.scope, name, selected, access);
            }
            Member::Module(name) => {
                let Some(binding) = self.paths.module_binding(AliasScope::Module(source), name)
                else {
                    return;
                };
                let Some(access) = self.glob_access(subscription, binding.access) else {
                    return;
                };
                self.bind_glob_module(subscription.scope, name, binding.target, access);
            }
        }
    }

    fn bind_glob_module(
        &mut self,
        scope: AliasScope,
        name: NameId,
        target: Option<ModuleTarget>,
        access: Access,
    ) {
        if Paths::add_module(&mut self.paths.module_globs, scope, name, target, access) {
            self.paths.publish_module(scope, name, &mut self.ready);
        }
    }

    fn bind_glob_macro(
        &mut self,
        scope: AliasScope,
        name: NameId,
        selected: Option<MacroId>,
        access: Access,
    ) {
        if Paths::add(&mut self.paths.globs, (scope, name), selected) {
            match scope {
                AliasScope::Module(module) => {
                    self.paths.access.entry((module, name)).or_insert(access);
                    self.paths.publish_macro(module, name, &mut self.ready);
                }
                AliasScope::Block(scope) => {
                    self.paths.local_alias_names.insert(name);
                    self.paths.wake(Key::Local(scope, name), &mut self.ready);
                }
                AliasScope::Prelude => self.paths.wake(Key::Prelude(name), &mut self.ready),
                AliasScope::Extern => unreachable!("extern aliases are declarations"),
            }
        }
    }

    /// Binds the attribute and derive entries of a procedural macro that a
    /// dependency re-exports.
    fn bind_metadata_hosts(
        &mut self,
        scope: AliasScope,
        alias: NameId,
        key: MacroKey,
        glob: bool,
        access: Access,
    ) {
        for kind in [ProcKind::Attribute, ProcKind::Derive] {
            if let Some(selected) = self.metadata_host(key, kind) {
                self.paths.bind_host(
                    scope,
                    alias,
                    kind,
                    glob,
                    HostBinding {
                        target: Some(selected),
                        access,
                    },
                    &mut self.ready,
                );
            }
        }
    }

    fn import_procedural_root(&mut self, import: &Import, prefixes: &[NameId]) -> bool {
        let &[crate_name] = prefixes else {
            return false;
        };
        if matches!(import.kind, ImportKind::Macro { .. } | ImportKind::Prelude) {
            return false;
        }
        let (original, explicit, implicit) =
            self.external_library(import.module, import.lexical, crate_name, import.absolute);
        let spelling = self.graph.names.get(original);
        let Some(hosts) = self
            .provider
            .proc_macros()
            .filter(|hosts| (explicit || implicit) && hosts.contains(spelling))
        else {
            return false;
        };
        match import.kind {
            ImportKind::Module(alias) => {
                if self
                    .paths
                    .extern_libraries
                    .insert((import.scope, alias), original)
                    .is_none()
                {
                    self.paths
                        .wake(Key::Module(import.scope, alias), &mut self.ready);
                }
            }
            ImportKind::Glob => {
                let Some(exports) = hosts.exports(spelling) else {
                    return false;
                };
                let entries: Vec<_> = exports
                    .into_iter()
                    .map(|(name, kind, entry)| (self.graph.names.intern(name), kind, entry))
                    .collect();
                for (name, kind, entry) in entries {
                    let Some(selected) = self.procedural_id(name, entry) else {
                        return false;
                    };
                    if kind == ProcKind::Bang {
                        self.bind_glob_macro(import.scope, name, Some(selected), import.access);
                    } else {
                        self.paths.bind_host(
                            import.scope,
                            name,
                            kind,
                            true,
                            HostBinding {
                                target: Some(selected),
                                access: import.access,
                            },
                            &mut self.ready,
                        );
                    }
                }
            }
            _ => unreachable!(),
        }
        true
    }

    fn glob_access(&self, subscription: Subscription, access: Access) -> Option<Access> {
        if !accessible(self.graph, access, subscription.module) {
            return None;
        }
        if let Some(narrower) = subscription.access.0
            && access.0.is_none_or(|base| {
                self.graph.modules.get(base).depth < self.graph.modules.get(narrower).depth
            })
        {
            Some(subscription.access)
        } else {
            Some(access)
        }
    }

    pub(super) fn path_result(&mut self, task: Task, result: Resolved) -> ExpandResult<()> {
        match result {
            Resolved::Macro(selected) => self.one(task, selected),
            Resolved::Pending(key) => {
                self.paths.delay(task, [key]);
                Ok(())
            }
            Resolved::Ambiguous(name) => {
                let span = self.graph.modules.file(task.site.file).span(task.site.node);
                Err(self.error(
                    task.site.file,
                    span.start,
                    format!("ambiguous macro name `{}`", self.graph.names.get(name)),
                    task.waiting.map(|_| task.parent),
                ))
            }
            Resolved::Unresolved => Err(self.unresolved(task)),
        }
    }
}

fn accessible(graph: &Graph, access: Access, mut module: ModuleId) -> bool {
    let Some(ancestor) = access.0 else {
        return true;
    };
    loop {
        if module == ancestor {
            return true;
        }
        let Some(parent) = graph.modules.get(module).parent else {
            return false;
        };
        module = parent;
    }
}

fn import_tree(
    file: &load::File,
    root: NodeId,
    path: &mut Vec<NameId>,
    out: &mut Vec<(NodeId, Option<NameId>, Vec<NameId>, bool)>,
    absolute: bool,
) {
    let Syntax::UseTree(id) = file.arena.node(root).kind else {
        unreachable!()
    };
    let entry = &file.arena.items.use_trees[id as usize];
    let start = path.len();
    let entered_absolute = entry
        .prefix
        .is_some_and(|prefix| super::super::resolve::append_path(file, prefix, path));
    let absolute = absolute || entered_absolute;
    if entry.group {
        for child in file.arena.children(entry.children) {
            import_tree(file, child, path, out, absolute);
        }
    } else if entry.glob && !path.is_empty() {
        out.push((root, None, path.clone(), absolute));
    } else if let Some(&last) = path.last() {
        out.push((
            root,
            Some(entry.alias.map_or(last, |node| file.name(node))),
            path.clone(),
            absolute,
        ));
    }
    path.truncate(start);
}
