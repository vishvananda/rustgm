use crate::source::Missing;
use crate::syntax::configuration::{BodyAttribute, BodyAttributeKind};
use crate::token_tree::TreeId;

use super::{
    ExpandResult, Expanded, FileId, HashMap, HashSet, ItemKind, MacroId, MacroSite, ModuleId,
    NameId, Names, NodeId, Offset, Session, Site, Syntax, Task, Work, load, paths, procedural,
};

pub(super) const BUILTIN_TEST: MacroId = u32::MAX;

impl Expanded {
    pub(super) fn is_test_attribute(&self, id: MacroId) -> bool {
        id == BUILTIN_TEST
            || self
                .source_builtin(id)
                .is_some_and(|builtin| builtin.name() == "test")
    }
}

#[derive(Default)]
pub(super) struct TestAttributes {
    lookup: Option<Box<paths::Paths>>,
    pending: HashMap<Site, Vec<TestAttribute>>,
    path: Vec<NameId>,
    pub(super) unresolved_before_test: Option<(FileId, Offset)>,
}

struct TestAttribute {
    start: TreeId,
    end: TreeId,
    first: NodeId,
    owner: NodeId,
    offset: Offset,
}

impl TestAttribute {
    fn new(file: &load::File, owner: NodeId, attr: BodyAttribute) -> Option<(NodeId, Self)> {
        let BodyAttributeKind::WordPath {
            start,
            end,
            first_node,
        } = attr.kind
        else {
            return None;
        };
        if attr.unsafe_wrapped {
            return None;
        }
        let function = file.unwrap(owner)?;
        Some((
            function,
            Self {
                start,
                end,
                first: first_node,
                owner,
                offset: attr.offset,
            },
        ))
    }

    fn direct(&self, file: &load::File) -> bool {
        self.end - self.start == 1 && attribute_word(file, self.start) == "test"
    }

    fn path(&self, file: &load::File, names: &Names, into: &mut Vec<NameId>) -> Option<()> {
        into.clear();
        for token in (self.start..self.end).step_by(2) {
            into.push(names.find(attribute_word(file, token))?);
        }
        Some(())
    }
}

impl Session<'_> {
    pub(super) fn bootstrap_test_attributes(&mut self) -> ExpandResult<()> {
        let procedural = self.proc_items.is_some();
        if self.options.test_enabled() && !procedural {
            return Ok(());
        }
        let test = self.graph.names.find("test");
        let mut owners = HashMap::default();
        if test.is_some() || procedural {
            // Source-level imports can declare an attribute alias after its
            // use. Close their dependencies before traversing any bodies.
            let replaced_modules = self.attribute_module_candidates()?;
            let mut hidden = HashSet::default();
            for index in 1..self.graph.modules.records.len() {
                let child = ModuleId::new(index);
                let module = self.graph.modules.get(child);
                if let Some(site) = module.declaration {
                    let parent = module.parent.ok_or(Missing("parent of declared module"))?;
                    if replaced_modules.contains(&site) || hidden.contains(&parent) {
                        hidden.insert(child);
                        continue;
                    }
                    let file = self.graph.modules.file(site.file);
                    let Syntax::Item(item, _) = file.arena.node(site.node).kind else {
                        unreachable!()
                    };
                    let span = file.arena.items.records[item.0 as usize]
                        .name
                        .ok_or(Missing("declared module name"))?;
                    let name = self.graph.names.intern(file.source.spelling(span));
                    self.module_member(parent, child, site, name);
                }
            }
            for (index, file) in self.graph.modules.files.iter().enumerate() {
                for &(owner, attr) in &file.configuration.body_attributes {
                    if matches!(attr.kind, BodyAttributeKind::WordPath { .. })
                        && let Some(node) = file.unwrap(owner)
                    {
                        owners.insert(
                            Site {
                                file: FileId::new(index),
                                node,
                            },
                            None,
                        );
                    }
                }
            }
            let mut imports = Vec::new();
            for (index, module) in self.graph.modules.records.iter().enumerate() {
                let module_id = ModuleId::new(index);
                if hidden.contains(&module_id) {
                    continue;
                }
                let file = self.graph.modules.file(module.file);
                for attributed in file.arena.children(module.items) {
                    let Some(node) = file.unwrap(attributed) else {
                        continue;
                    };
                    let site = Site {
                        file: module.file,
                        node,
                    };
                    if let Syntax::Item(id, _) = file.arena.node(node).kind {
                        let item = &file.arena.items.records[id.0 as usize];
                        match item.kind {
                            ItemKind::Use(tree) => {
                                imports.push((module_id, site, tree, item.visibility, attributed));
                            }
                            ItemKind::Function { .. } => {
                                if let Some(entry) = owners.get_mut(&site) {
                                    *entry = Some(module_id);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            for (module, site, tree, visibility, attributed) in imports {
                if attributed != site.node
                    && self.may_replace_item(Site {
                        node: attributed,
                        ..site
                    })?
                {
                    continue;
                }
                self.macro_imports(module, site, tree, visibility);
            }
            self.close_test_imports();
        }

        // A crate with procedural macros still needs the import preview
        // under --test. Only strip test functions when cfg(test) is off.
        if !self.options.test_enabled() {
            for index in 0..self.graph.modules.files.len() {
                let file = FileId::new(index);
                self.collect_test_attributes(file, 0, |node| {
                    owners.get(&Site { file, node }).copied().flatten()
                });
            }
        }

        let preview = std::mem::take(&mut self.paths);
        if self.expansion.test_import.is_some() || procedural {
            self.tests.lookup = Some(Box::new(preview.into_test_lookup()));
        }
        Ok(())
    }

    pub(super) fn source_attribute_paths(&self) -> Option<&paths::Paths> {
        self.tests.lookup.as_deref()
    }

    fn attribute_module_candidates(&mut self) -> ExpandResult<HashSet<Site>> {
        if self.proc_items.is_none() {
            return Ok(HashSet::default());
        }
        let mut candidates = HashSet::default();
        for index in 0..self.graph.modules.files.len() {
            let file = FileId::new(index);
            let unit = self.graph.modules.file(file);
            let modules: Vec<_> = unit
                .configuration
                .owners
                .iter()
                .filter_map(|owner| {
                    let node = unit.unwrap(owner.node)?;
                    let Syntax::Item(id, _) = unit.arena.node(node).kind else {
                        return None;
                    };
                    matches!(
                        unit.arena.items.records[id.0 as usize].kind,
                        ItemKind::Module(..)
                    )
                    .then_some((owner.node, node))
                })
                .collect();
            for (owner, node) in modules {
                if self.may_replace_item(Site { file, node: owner })? {
                    candidates.insert(Site { file, node });
                }
            }
        }
        Ok(candidates)
    }

    pub(super) fn index_test_attributes(&mut self, file: FileId, start: usize) {
        if self.options.body_attributes() && !self.options.test_enabled() {
            self.collect_test_attributes(file, start, |_| None);
        }
    }

    pub(super) fn index_expanded_test_attributes(
        &mut self,
        task: Task,
        root: NodeId,
        start: usize,
    ) {
        if !self.options.body_attributes() || self.options.test_enabled() {
            return;
        }
        let file = self.graph.modules.file(task.site.file);
        if file.configuration.body_attributes.len() == start {
            return;
        }
        let items = match file.arena.node(root).kind {
            Syntax::Expansion(items, _) if matches!(task.grammar, MacroSite::Items(_)) => {
                Some(items)
            }
            _ => None,
        };
        // Resolve a lone emitted item's known alias in the caller's scope.
        let immediate = items.and_then(|items| {
            let mut items = file.arena.children(items);
            if items.len() == 1 {
                file.unwrap(items.next()?)
            } else {
                None
            }
        });
        let pending = self.tests.pending.len();
        self.collect_test_attributes(task.site.file, start, |node| {
            (immediate == Some(node)).then_some(task.module)
        });
        if self.tests.pending.len() == pending || self.scope.local_scopes().next().is_some() {
            return;
        }
        let Some(items) = items else {
            return;
        };
        let file = self.graph.modules.file(task.site.file);
        let imports: Vec<_> = file
            .arena
            .children(items)
            .filter_map(|node| {
                let node = file.unwrap(node)?;
                let Syntax::Item(id, _) = file.arena.node(node).kind else {
                    return None;
                };
                let item = &file.arena.items.records[id.0 as usize];
                let ItemKind::Use(tree) = item.kind else {
                    return None;
                };
                Some((Site { node, ..task.site }, tree, item.visibility))
            })
            .collect();
        if imports.is_empty() {
            return;
        }

        // A parsed item list can introduce an alias after the test function.
        // Close the imports in the attribute lookup before walking its bodies.
        let mut preview = self.tests.lookup.take().unwrap_or_default();
        std::mem::swap(&mut self.paths, &mut preview);
        let ready = std::mem::take(&mut self.ready);
        let scope = std::mem::take(&mut self.scope);
        for (site, tree, visibility) in imports {
            self.macro_imports(task.module, site, tree, visibility);
        }
        self.close_test_imports();
        self.scope = scope;
        self.ready = ready;
        std::mem::swap(&mut self.paths, &mut preview);
        if self.expansion.test_import.is_some() {
            *preview = std::mem::take(&mut *preview).into_test_lookup();
            self.tests.lookup = Some(preview);
        }
    }

    fn close_test_imports(&mut self) {
        while let Some(work) = self.ready.pop_front() {
            match work {
                Work::Import(import) => self.solve_macro_import(import),
                Work::Glob(subscription, module, member) => {
                    self.propagate_glob(subscription, module, member);
                }
                _ => unreachable!(),
            }
        }
    }

    fn collect_test_attributes(
        &mut self,
        file_id: FileId,
        start: usize,
        module_of: impl Fn(NodeId) -> Option<ModuleId>,
    ) {
        let file = self.graph.modules.file(file_id);
        let can_alias = self.graph.names.find("test").is_some();
        let mut removed = Vec::new();
        let mut seen = HashSet::default();
        let mut preceding = None;
        for &(owner, attr) in &file.configuration.body_attributes[start..] {
            let Some((node, attr)) = TestAttribute::new(file, owner, attr) else {
                continue;
            };
            let site = Site {
                file: file_id,
                node,
            };
            if attr.direct(file)
                || module_of(node).is_some_and(|module| {
                    attr.path(file, &self.graph.names, &mut self.tests.path)
                        .is_some()
                        && self.paths.test_attribute(
                            self.graph,
                            self.expansion,
                            module,
                            &self.tests.path,
                            self.scope.local_scopes(),
                        ) == Some(true)
                })
            {
                if seen.insert(site) {
                    if let Some((prior, offset)) = preceding
                        && prior == site
                    {
                        self.tests
                            .unresolved_before_test
                            .get_or_insert((file_id, offset));
                    }
                    removed.push((attr.first, attr.owner));
                } else {
                    self.expansion
                        .duplicate_test_attributes
                        .push((file_id, attr.offset));
                }
            } else {
                // An unresolved active attribute before #[test] must be expanded
                // first. Attributes following a removed item are never reached.
                if self.proc_items.is_none()
                    && attr.end == attr.start + 1
                    && !procedural::items::inert_word(attribute_word(file, attr.start))
                {
                    preceding = Some((site, attr.offset));
                }
                if can_alias
                    || (attr.end > attr.start + 1 && attribute_word(file, attr.end - 1) == "test")
                {
                    self.tests.pending.entry(site).or_default().push(attr);
                }
            }
        }
        self.expansion.test_attribute_used |= !removed.is_empty();
        let file = &mut self.graph.modules.files[file_id.index()];
        for (first, last) in removed {
            file.configuration.disable(file.arena.len(), first, last);
        }
    }

    pub(super) fn remove_test_function(&mut self, module: ModuleId, site: Site) {
        let Some(attrs) = self.tests.pending.remove(&site) else {
            return;
        };
        if !self
            .graph
            .modules
            .file(site.file)
            .configuration
            .is_active(site.node)
        {
            return;
        }
        let mut path = std::mem::take(&mut self.tests.path);
        let mut removed = None;
        for attr in attrs {
            let file = self.graph.modules.file(site.file);
            // A qualified attribute may be the only mention of any of these
            // names in the crate. The parser does not intern attribute tokens.
            if attr.end > attr.start + 1 && attribute_word(file, attr.end - 1) == "test" {
                path.clear();
                for token in (attr.start..attr.end).step_by(2) {
                    path.push(self.graph.names.intern(attribute_word(file, token)));
                }
            } else if attr.path(file, &self.graph.names, &mut path).is_none() {
                continue;
            }
            let selected = self.paths.test_attribute(
                self.graph,
                self.expansion,
                module,
                &path,
                self.scope.local_scopes(),
            );
            let selected = selected.or_else(|| {
                self.tests.lookup.as_ref()?.test_attribute(
                    self.graph,
                    self.expansion,
                    module,
                    &path,
                    std::iter::empty(),
                )
            });
            if selected.unwrap_or_else(|| self.imported_test_attribute(module, &path)) {
                if removed.is_some() {
                    self.expansion
                        .duplicate_test_attributes
                        .push((site.file, attr.offset));
                } else {
                    removed = Some((attr.first, attr.owner));
                }
            }
        }
        self.tests.path = path;
        if let Some((first, owner)) = removed {
            self.expansion.test_attribute_used = true;
            let file = &mut self.graph.modules.files[site.file.index()];
            file.configuration.disable(file.arena.len(), first, owner);
        }
    }
}

fn attribute_word(file: &load::File, token: TreeId) -> &str {
    let spelling = file
        .source
        .spelling(file.arena.forest.nodes[token as usize].span);
    spelling.strip_prefix("r#").unwrap_or(spelling)
}
