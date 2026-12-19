mod anonymous;
mod globs;
mod shared;
mod visibility;

use crate::fasthash::{HashMap, HashSet};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Range;

use crate::syntax::items::UseTree;

use super::collect::Resolver;
use super::resolve::{Found, Missing, Query, append_path, path_part_offset};
use super::{
    Access, Binding, DefId, Definition, FileId, Graph, ImportId, Key, Kind, ModuleId, NameId,
    Namespace, NodeId, Origin, ROOT, ROOT_SCOPE, Result, ScopeId, Site, Syntax,
};
use globs::Globs;

#[derive(Clone, Copy)]
enum Leaf {
    Glob,
    Explicit {
        name: NameId,
        type_only: bool,
        anonymous: bool,
    },
}

pub(super) struct Import {
    site: Site,
    scope: ScopeId,
    access: Access,
    path: Range<usize>,
    context: u32,
    binding_context: u32,
    absolute: bool,
    leaf: Leaf,
    targets: [Option<Binding>; 3],
    glob_scope: Option<ScopeId>,
}

impl Import {
    pub(super) fn site_and_module(&self, graph: &Graph) -> (Site, ModuleId) {
        (self.site, graph.scope(self.scope).module)
    }

    pub(super) fn resolved_targets(&self) -> impl Iterator<Item = (Site, DefId)> + '_ {
        self.targets
            .iter()
            .flatten()
            .map(|binding| (self.site, binding.def))
    }

    fn anonymous_type(&self) -> Option<Binding> {
        if !matches!(
            self.leaf,
            Leaf::Explicit {
                anonymous: true,
                ..
            }
        ) {
            return None;
        }
        self.targets[Namespace::Type as usize]
    }
}

pub(super) struct EmptyGroup {
    site: Site,
    scope: ScopeId,
    absolute: bool,
    path: Range<usize>,
    context: u32,
}

#[derive(Clone, Copy)]
enum ImportError {
    Missing,
    Private,
    Ambiguous,
    External,
    AboveRoot,
    AssociatedItem,
    NotModule,
}

struct Attempt {
    targets: [Option<Binding>; 3],
    glob_scope: Option<ScopeId>,
    error: Option<ImportError>,
}

impl Attempt {
    fn error(error: ImportError) -> Self {
        Self {
            targets: [None; 3],
            glob_scope: None,
            error: Some(error),
        }
    }
}

impl From<Missing> for ImportError {
    fn from(value: Missing) -> Self {
        match value {
            Missing::Name(_) | Missing::Member(..) | Missing::Expansion(_) => Self::Missing,
            Missing::Private(..) => Self::Private,
            Missing::Ambiguous(..) => Self::Ambiguous,
            Missing::AboveRoot => Self::AboveRoot,
            Missing::AssociatedImport => Self::AssociatedItem,
            Missing::External => Self::External,
        }
    }
}

impl ImportError {
    fn message(self) -> &'static str {
        match self {
            Self::Missing => "unresolved import",
            Self::Private => "private import or widened visibility",
            Self::Ambiguous => "ambiguous import path binding",
            Self::External => "external-crate paths require external metadata",
            Self::AboveRoot => "super escapes crate root",
            Self::AssociatedItem => "associated items cannot be imported",
            Self::NotModule => "glob target is not a module or enum",
        }
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Event {
    Path(ImportId),
    Glob(ImportId, Key),
}

// Most keys have a single dependent. Large fanouts retain deterministic
// import order and can add or remove an edge without scanning other users.
enum Users {
    One(ImportId),
    Many(BTreeSet<ImportId>),
}

impl Users {
    fn add<K: Eq + std::hash::Hash>(index: &mut HashMap<K, Self>, key: K, id: ImportId) {
        use std::collections::hash_map::Entry;
        match index.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(Self::One(id));
            }
            Entry::Occupied(mut entry) => match entry.get_mut() {
                Self::One(other) if *other != id => {
                    let both = BTreeSet::from([*other, id]);
                    entry.insert(Self::Many(both));
                }
                Self::Many(users) => {
                    users.insert(id);
                }
                Self::One(_) => {}
            },
        }
    }

    fn remove<K: Eq + std::hash::Hash>(index: &mut HashMap<K, Self>, key: K, id: ImportId) {
        if let std::collections::hash_map::Entry::Occupied(mut entry) = index.entry(key) {
            match entry.get_mut() {
                Self::One(other) if *other == id => {
                    entry.remove();
                }
                Self::Many(users) => {
                    users.remove(&id);
                    if users.len() == 1
                        && let Some(&last) = users.first()
                    {
                        entry.insert(Self::One(last));
                    }
                }
                Self::One(_) => {}
            }
        }
    }

    fn each(&self, f: impl FnMut(ImportId)) {
        match self {
            Self::One(id) => std::iter::once(*id).for_each(f),
            Self::Many(users) => users.iter().copied().for_each(f),
        }
    }
}

#[derive(Default)]
struct Candidates {
    explicit: Vec<(ImportId, Binding)>,
    globs: Globs,
}

struct Worklist {
    queue: VecDeque<Event>,
    queued: Vec<bool>,
    dependencies: HashMap<Key, Users>,
    watched: Vec<Vec<Key>>,
    scratch: Vec<Key>,
    seen: HashSet<Key>,
    glob_users: HashMap<ScopeId, Users>,
    candidates: HashMap<Key, Candidates>,
    errors: Vec<Option<ImportError>>,
    dirty: VecDeque<Event>,
    invalidating: HashSet<Event>,
    budget: usize,
}

impl Worklist {
    fn new(count: usize) -> Self {
        Self {
            queue: (0..count)
                .map(|index| Event::Path(ImportId::new(index)))
                .collect(),
            queued: vec![true; count],
            dependencies: HashMap::default(),
            watched: (0..count).map(|_| Vec::new()).collect(),
            scratch: Vec::new(),
            seen: HashSet::default(),
            glob_users: HashMap::default(),
            candidates: HashMap::default(),
            errors: vec![None; count],
            dirty: VecDeque::new(),
            invalidating: HashSet::default(),
            budget: 1_000_000usize.saturating_add(count.saturating_mul(128)),
        }
    }

    fn depend(&mut self, id: ImportId) {
        let previous = &mut self.watched[id.index()];
        self.seen.extend(self.scratch.drain(..));
        previous.retain(|&key| {
            if self.seen.remove(&key) {
                true
            } else {
                Users::remove(&mut self.dependencies, key, id);
                false
            }
        });
        for key in self.seen.drain() {
            Users::add(&mut self.dependencies, key, id);
            previous.push(key);
        }
    }

    fn notify(&mut self, key: Key, source: ImportId) {
        if let Some(users) = self.dependencies.get(&key) {
            users.each(|id| {
                if id != source && !std::mem::replace(&mut self.queued[id.index()], true) {
                    self.queue.push_back(Event::Path(id));
                }
            });
        }
        if let Some(users) = self.glob_users.get(&key.scope) {
            users.each(|id| self.queue.push_back(Event::Glob(id, key)));
        }
    }

    fn replay_path(&mut self, id: ImportId) {
        if !std::mem::replace(&mut self.queued[id.index()], true) {
            self.queue.push_back(Event::Path(id));
        }
    }

    fn dirty_users(&mut self, key: Key) {
        if let Some(users) = self.dependencies.get(&key) {
            users.each(|id| self.dirty.push_back(Event::Path(id)));
        }
        if let Some(users) = self.glob_users.get(&key.scope) {
            users.each(|id| self.dirty.push_back(Event::Glob(id, key)));
        }
    }

    // Remove old derived bindings before replaying their consumers. A glob
    // cycle can otherwise keep a definition alive after its only seed changes.
    // Ordinary additions only queue individual affected paths and glob edges.
    fn invalidate(&mut self, resolver: &mut Resolver, event: Event) -> Result {
        self.dirty.push_back(event);
        while let Some(event) = self.dirty.pop_front() {
            if !self.invalidating.insert(event) {
                continue;
            }
            match event {
                Event::Path(id) => {
                    let import = &mut resolver.graph.imports[id.index()];
                    let scope = import.scope;
                    let contexts = (import.context, import.binding_context);
                    let targets = std::mem::take(&mut import.targets);
                    let previous = import.glob_scope.take();
                    if let Leaf::Explicit {
                        name,
                        anonymous: false,
                        ..
                    } = import.leaf
                    {
                        for ns in Namespace::ITEMS {
                            if targets[ns as usize].is_some() {
                                let key = Key {
                                    context: contexts.1,
                                    scope,
                                    name,
                                    namespace: ns,
                                };
                                self.change(resolver, id, key, None, false)?;
                            }
                        }
                    }
                    if let Some(source) = previous {
                        Users::remove(&mut self.glob_users, source, id);
                        let mut next = resolver.graph.scope(source).first;
                        while let Some(slot) = next {
                            let slot = &resolver.graph.slots[slot.index()];
                            next = slot.next;
                            if slot.key.context != 0 && slot.key.context != contexts.0 {
                                continue;
                            }
                            let key = Key {
                                scope,
                                context: contexts.1,
                                ..slot.key
                            };
                            self.charge(1, &resolver.graph, id)?;
                            self.change(resolver, id, key, None, true)?;
                        }
                    }
                    self.replay_path(id);
                }
                Event::Glob(id, key) => {
                    let import = &resolver.graph.imports[id.index()];
                    if import.glob_scope == Some(key.scope)
                        && (key.context == 0 || key.context == import.context)
                    {
                        let destination = Key {
                            scope: import.scope,
                            context: import.binding_context,
                            ..key
                        };
                        self.change(resolver, id, destination, None, true)?;
                        self.queue.push_back(event);
                    }
                }
            }
        }
        self.invalidating.clear();
        Ok(())
    }

    fn charge(&mut self, work: usize, graph: &Graph, id: ImportId) -> Result {
        self.budget = self.budget.checked_sub(work).ok_or_else(|| {
            graph.error(
                graph.imports[id.index()].site,
                "import resolution budget exceeded",
            )
        })?;
        Ok(())
    }

    fn change(
        &mut self,
        resolver: &mut Resolver,
        id: ImportId,
        key: Key,
        value: Option<Binding>,
        glob: bool,
    ) -> Result {
        let previous = resolver.graph.binding(key);
        let direct = previous.is_some_and(|binding| binding.origin == Origin::Direct);
        if glob
            && direct
            && (resolver.graph.source_options.cap_lints
                || previous.is_some_and(|binding| binding.access == Access::PUBLIC)
                || resolver.graph.imports[id.index()].access != Access::PUBLIC)
        {
            return Ok(());
        }
        let candidates = if value.is_some() {
            self.candidates.entry(key).or_default()
        } else if let Some(candidates) = self.candidates.get_mut(&key) {
            candidates
        } else {
            return Ok(());
        };
        let updated = if glob {
            candidates.globs.set(&resolver.graph, id, value)?
        } else {
            let list = &mut candidates.explicit;
            match (list.iter().position(|(owner, _)| *owner == id), value) {
                (Some(index), Some(value)) if list[index].1 != value => list[index].1 = value,
                (Some(index), None) => {
                    list.remove(index);
                }
                (None, Some(value)) => list.push((id, value)),
                _ => return Ok(()),
            }
            true
        };
        if !updated {
            return Ok(());
        }
        if direct {
            return Ok(());
        }
        let invalidate = value.is_none() && (!glob || candidates.explicit.is_empty());
        let lengths = candidates.explicit.len();
        let selected = candidates
            .explicit
            .first()
            .map(|(_, binding)| *binding)
            .or_else(|| candidates.globs.selected(&resolver.graph));
        self.charge(lengths + 1, &resolver.graph, id)?;
        let changed = resolver.graph.put_binding(key, selected);
        if invalidate {
            self.dirty_users(key);
        } else if changed {
            self.notify(key, id);
        }
        Ok(())
    }
}

impl Resolver {
    pub(super) fn collect_imports(
        &mut self,
        file: FileId,
        node: NodeId,
        scope: ScopeId,
        access: Access,
    ) -> Result {
        let mut path = std::mem::take(&mut self.path_scratch);
        let root = Site { file, node };
        self.import_tree((root, root), scope, access, &mut path, (false, 0, 0))?;
        self.path_scratch = path;
        Ok(())
    }

    fn import_tree(
        &mut self,
        (site, owner): (Site, Site),
        scope: ScopeId,
        access: Access,
        path: &mut Vec<NameId>,
        (absolute, mut context, inherited_tail): (bool, u32, u32),
    ) -> Result {
        let Syntax::UseTree(id) = self.graph.syntax(site) else {
            unreachable!()
        };
        let file = self.graph.modules.file(site.file);
        let &UseTree {
            prefix,
            children,
            glob,
            group,
            alias,
        } = &file.arena.items.use_trees[id as usize];
        let mark = path.len();
        let absolute = prefix.is_some_and(|node| append_path(file, node, path)) || absolute;
        let tail = if let Some(prefix) = prefix {
            if mark == 0 {
                context = self
                    .graph
                    .item_context_at(site.file, path_part_offset(file, prefix, false));
            }
            self.graph
                .item_context_at(site.file, path_part_offset(file, prefix, true))
        } else {
            inherited_tail
        };
        let count = file.arena.children(children).len();
        if group {
            for index in 0..count {
                let node = self
                    .graph
                    .modules
                    .file(site.file)
                    .arena
                    .child_at(children, index)
                    .ok_or(crate::source::Missing("syntax child"))?;
                self.import_tree(
                    (Site { node, ..site }, owner),
                    scope,
                    access,
                    path,
                    (absolute, context, tail),
                )?;
            }
            if count == 0 && !path.is_empty() {
                self.prepare_extern_path(site, scope, path, absolute, Some(owner));
                let start = self.graph.import_paths.len();
                self.graph.import_paths.extend_from_slice(path);
                self.empty_groups.push(EmptyGroup {
                    site,
                    scope,
                    absolute,
                    path: start..start + path.len(),
                    context,
                });
            }
        } else if glob || !path.is_empty() && prefix.is_some() {
            let mut end = path.len();
            let (leaf, binding_context) = if glob {
                (Leaf::Glob, tail)
            } else {
                let last = path[end - 1];
                let prefix_self = self.graph.names.get(last) == "self" && end > 1;
                if prefix_self {
                    end -= 1;
                }
                let name = alias.map_or(path[end - 1], |node| file.name(node));
                let anonymous = self.graph.names.get(name) == "_";
                let binding_context = alias.map_or(
                    if prefix_self && end == mark {
                        inherited_tail
                    } else {
                        tail
                    },
                    |node| self.graph.item_context_at(site.file, file.span(node).start),
                );
                (
                    Leaf::Explicit {
                        name,
                        type_only: prefix_self || anonymous,
                        anonymous,
                    },
                    binding_context,
                )
            };
            self.prepare_extern_path(site, scope, &path[..end], absolute, Some(owner));
            let start = self.graph.import_paths.len();
            self.graph.import_paths.extend_from_slice(&path[..end]);
            self.graph.imports.push(Import {
                site,
                scope,
                access,
                path: start..start + end,
                context,
                binding_context,
                absolute,
                leaf,
                targets: [None; 3],
                glob_scope: None,
            });
        }
        path.truncate(mark);
        Ok(())
    }

    pub(super) fn solve_imports(&mut self) -> Result {
        if self.graph.imports.is_empty() && self.empty_groups.is_empty() {
            return Ok(());
        }
        let mut any_conflict: Option<(ImportId, Key)> = None;
        let mut library_prefixes = BTreeMap::<ImportId, Vec<DefId>>::new();
        let mut private = shared::PrivateGlobs::plan(&self.graph);
        let paths = std::mem::take(&mut self.graph.import_paths);
        let mut work = Worklist::new(self.graph.imports.len());
        while let Some(event) = work.queue.pop_front() {
            match event {
                Event::Path(id) => {
                    work.queued[id.index()] = false;
                    let import = &self.graph.imports[id.index()];
                    let scope = import.scope;
                    let access = import.access;
                    let binding_context = import.binding_context;
                    let query = Query {
                        scope,
                        namespace: Namespace::Type,
                        context: import.context,
                        absolute: import.absolute,
                        importing: true,
                        library_prefixes: self.graph.check_library_prefixes,
                    };
                    let leaf = import.leaf;
                    let names = &paths[import.path.clone()];
                    let textual = self
                        .graph
                        .expansion
                        .as_ref()
                        .and_then(|expansion| expansion.textual_import(import.site));
                    self.library_path.clear();
                    let attempt =
                        self.attempt_import(query, access, leaf, (names, textual), |key| {
                            work.scratch.push(key);
                        });
                    if self.graph.check_library_prefixes {
                        if self.library_path.is_empty() {
                            library_prefixes.remove(&id);
                        } else {
                            let prefix = library_prefixes.entry(id).or_default();
                            prefix.clear();
                            prefix.append(&mut self.library_path);
                        }
                    }
                    work.charge(work.scratch.len() + 1, &self.graph, id)?;
                    work.depend(id);
                    work.errors[id.index()] = attempt.error;
                    match leaf {
                        Leaf::Explicit {
                            name, anonymous, ..
                        } => {
                            let previous = self.graph.imports[id.index()].targets;
                            if !anonymous
                                && previous.iter().zip(attempt.targets).any(|(old, new)| {
                                    old.is_some()
                                        && old.map(|binding| Binding {
                                            origin: Origin::Import(id),
                                            ..binding
                                        }) != new.map(|binding| Binding {
                                            origin: Origin::Import(id),
                                            ..binding
                                        })
                                })
                            {
                                work.invalidate(self, event)?;
                                continue;
                            }
                            self.graph.imports[id.index()].targets = attempt.targets;
                            if !anonymous {
                                for ns in Namespace::ITEMS {
                                    let index = ns as usize;
                                    let value = attempt.targets[index];
                                    if previous[index] != value {
                                        work.change(
                                            self,
                                            id,
                                            Key {
                                                context: binding_context,
                                                scope,
                                                name,
                                                namespace: ns,
                                            },
                                            value.map(|binding| Binding {
                                                origin: Origin::Import(id),
                                                ..binding
                                            }),
                                            false,
                                        )?;
                                    }
                                }
                            }
                        }
                        Leaf::Glob => {
                            let previous = self.graph.imports[id.index()].glob_scope;
                            if previous != attempt.glob_scope {
                                if previous.is_some() {
                                    work.invalidate(self, event)?;
                                    continue;
                                }
                                if let Some(target) = attempt.glob_scope {
                                    self.graph.imports[id.index()].glob_scope = Some(target);
                                    Users::add(&mut work.glob_users, target, id);
                                    self.update_glob(&mut work, &mut private, id, target)?;
                                }
                            }
                        }
                    }
                }
                Event::Glob(id, key) => {
                    if self.graph.imports[id.index()].glob_scope == Some(key.scope) {
                        self.glob_binding(&mut work, id, key)?;
                    }
                }
            }
        }
        for (&key, candidates) in &work.candidates {
            let direct = self
                .graph
                .binding(key)
                .is_some_and(|binding| binding.origin == Origin::Direct);
            if let Some(id) = candidates
                .explicit
                .iter()
                .map(|(id, _)| *id)
                .min_by_key(|id| id.index())
                .filter(|_| direct)
                .or_else(|| {
                    let ids = candidates.explicit.iter().map(|(id, _)| id.index());
                    let first = ids.clone().min()?;
                    ids.filter(|id| *id != first).min().map(ImportId::new)
                })
            {
                let order = (id.index(), key.namespace as u8);
                if any_conflict
                    .is_none_or(|(other, key)| order < (other.index(), key.namespace as u8))
                {
                    any_conflict = Some((id, key));
                }
            }
        }
        for (index, error) in work.errors.into_iter().enumerate() {
            let site = self.graph.imports[index].site;
            if let Some(error) = error {
                return Err(self.graph.error(site, error.message()));
            }
            if let Some((id, key)) = any_conflict
                && id.index() == index
            {
                let message = format!(
                    "duplicate imported {} name `{}`",
                    key.namespace.label(),
                    self.graph.names.get(key.name)
                );
                return Err(self.graph.error(site, message));
            }
        }
        for group in std::mem::take(&mut self.empty_groups) {
            let query = Query {
                scope: group.scope,
                namespace: Namespace::Type,
                context: group.context,
                absolute: group.absolute,
                importing: true,
                library_prefixes: self.graph.check_library_prefixes,
            };
            self.library_path.clear();
            self.lookup_path(query, &paths[group.path], |_| {})
                .map_err(|error| {
                    self.graph
                        .error(group.site, ImportError::from(error).message())
                })?;
            self.graph
                .library_prefixes
                .extend(self.library_path.drain(..).map(|def| (group.site, def)));
        }
        for (id, defs) in library_prefixes {
            let site = self.graph.imports[id.index()].site;
            self.graph
                .library_prefixes
                .extend(defs.into_iter().map(|def| (site, def)));
        }
        self.graph.import_paths = paths;
        private.publish(&mut self.graph);
        if !self.graph.source_options.cap_lints {
            self.graph.hidden_glob_reexports =
                visibility::hidden_glob_reexports(&self.graph, &work.candidates);
        }
        Ok(())
    }

    fn attempt_import(
        &mut self,
        base: Query,
        access: Access,
        leaf: Leaf,
        (names, textual): (&[NameId], Option<DefId>),
        mut watch: impl FnMut(Key),
    ) -> Attempt {
        match leaf {
            Leaf::Glob => match self.lookup_path(base, names, &mut watch) {
                Ok(found) => {
                    if let Found::Binding(binding) = found
                        && base.library_prefixes
                        && self.graph.unstable_library_item(binding.def)
                    {
                        self.library_path.push(binding.def);
                    }
                    if let Found::Binding(binding) = found
                        && !matches!(
                            self.graph.def(binding.def).kind,
                            Kind::Module | Kind::Enum | Kind::ExternCrate
                        )
                    {
                        return Attempt::error(ImportError::NotModule);
                    }
                    let glob_scope = found
                        .scope(&self.graph)
                        .filter(|target| *target != base.scope);
                    if let Some(scope) = glob_scope {
                        self.external_glob(scope);
                    }
                    let error = glob_scope.is_none().then_some(ImportError::Missing);
                    Attempt {
                        targets: [None; 3],
                        glob_scope,
                        error,
                    }
                }
                Err(error) => Attempt::error(error.into()),
            },
            Leaf::Explicit { type_only, .. } => {
                let mut result = Attempt {
                    targets: [None; 3],
                    glob_scope: None,
                    error: None,
                };
                let mut permissible = false;
                let mut unavailable = ImportError::Missing;
                for namespace in Namespace::ITEMS {
                    if type_only && namespace != Namespace::Type {
                        break;
                    }
                    let found = match textual.filter(|_| namespace == Namespace::Macro) {
                        Some(def) => {
                            let declared = self.graph.def(def).access;
                            // A lexical macro can gain a path anywhere in its crate.
                            // Only a macro_export declaration can cross the crate boundary.
                            let access =
                                if declared != Access::PUBLIC && self.graph.has_source_sysroot() {
                                    Access::local(ROOT)
                                } else {
                                    declared
                                };
                            Ok(Found::Binding(Binding {
                                access,
                                ..Self::fallback(def)
                            }))
                        }
                        None => self.lookup_path(
                            Query {
                                namespace,
                                library_prefixes: base.library_prefixes
                                    && namespace == Namespace::Type,
                                ..base
                            },
                            names,
                            &mut watch,
                        ),
                    };
                    let found = match found {
                        Err(Missing::Name(_))
                            if namespace == Namespace::Macro
                                && !base.absolute
                                && names.len() == 1
                                && let Some(def) = self
                                    .graph
                                    .expansion
                                    .as_ref()
                                    .and_then(|expansion| expansion.test_definition)
                                && self.graph.def(def).name == names[0] =>
                        {
                            Ok(Found::Binding(Self::fallback(def)))
                        }
                        Ok(Found::Scope(scope)) if namespace == Namespace::Type => {
                            Ok(Found::Binding(self.module_binding(scope)))
                        }
                        found => found,
                    };
                    match found {
                        Ok(Found::Binding(binding)) => {
                            permissible |= match access.0 {
                                Some(target) => self.graph.allows(binding.access, target),
                                None => binding.access == Access::PUBLIC,
                            };
                            result.targets[namespace as usize] = Some(Binding {
                                access: self.graph.narrower_access(access, binding.access),
                                ..binding
                            });
                        }
                        Err(Missing::Ambiguous(..)) => {
                            return Attempt::error(ImportError::Ambiguous);
                        }
                        Err(error) if matches!(unavailable, ImportError::Missing) => {
                            unavailable = error.into();
                        }
                        _ => {}
                    }
                }
                if result.targets.iter().all(Option::is_none) {
                    Attempt::error(unavailable)
                } else if !permissible {
                    Attempt::error(ImportError::Private)
                } else {
                    result
                }
            }
        }
    }

    fn module_binding(&mut self, scope: ScopeId) -> Binding {
        let module = self.graph.scope(scope).module;
        let record = self.graph.modules.get(module);
        let def = if let Some(def) = record.definition {
            def
        } else {
            let def = self.graph.new_def(Definition {
                name: record.name,
                scope,
                namespace: Namespace::Type,
                kind: Kind::Module,
                access: Access::PUBLIC,
                site: None,
                members: Some(scope),
            });
            self.graph.modules.records[module.index()].definition = Some(def);
            def
        };
        Binding {
            access: self.graph.def(def).access,
            ..Self::fallback(def)
        }
    }

    fn update_glob(
        &mut self,
        work: &mut Worklist,
        private: &mut shared::PrivateGlobs,
        id: ImportId,
        source: ScopeId,
    ) -> Result {
        let scope = self.graph.imports[id.index()].scope;
        if let Some((keys, scanned)) = private.keys(&self.graph, scope, source) {
            work.charge(scanned, &self.graph, id)?;
            for &key in keys {
                self.glob_binding(work, id, key)?;
            }
            return Ok(());
        }
        let mut next = self.graph.scope(source).first;
        while let Some(index) = next {
            let slot = &self.graph.slots[index.index()];
            next = slot.next;
            let key = slot.key;
            self.glob_binding(work, id, key)?;
        }
        Ok(())
    }

    fn glob_binding(&mut self, work: &mut Worklist, id: ImportId, key: Key) -> Result {
        let import = &self.graph.imports[id.index()];
        let scope = import.scope;
        if key.context != 0 && key.context != import.context {
            return Ok(());
        }
        let module = self.graph.scope(scope).module;
        let binding = self
            .graph
            .binding(key)
            .filter(|binding| {
                Namespace::ITEMS.contains(&key.namespace)
                    && self.graph.allows(binding.access, module)
            })
            .map(|binding| Binding {
                origin: Origin::Glob(id),
                access: self.graph.narrower_access(import.access, binding.access),
                ..binding
            });
        work.charge(1, &self.graph, id)?;
        let destination = Key {
            scope,
            context: import.binding_context,
            ..key
        };
        let previous = work
            .candidates
            .get(&destination)
            .and_then(|candidates| candidates.globs.get(id));
        // Widening access and gaining ambiguity add facts. Retracting and
        // replaying those updates would keep a seeded glob cycle oscillating.
        let retracts = previous.is_some_and(|old| {
            binding.is_none_or(|new| {
                if new.ambiguous && !old.ambiguous {
                    return false;
                }
                !new.ambiguous && (old.ambiguous || old.def != new.def)
                    || self.graph.narrower_access(old.access, new.access) != old.access
            })
        });
        if retracts {
            work.invalidate(self, Event::Glob(id, key))
        } else {
            work.change(self, id, destination, binding, true)
        }
    }
}
