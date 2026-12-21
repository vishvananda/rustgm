use crate::names::metadata::{
    Exports, MACRO_EDITION, MacroKey, MacroPaths, TOKEN_EDITIONS, WireResult, Writer,
};
use crate::procedural::Kind as ProcKind;
use crate::source::Missing;
use crate::source::Source;
use crate::token_tree::{Delimiter, Forest, TreeKind};

use super::{
    Context, DefId, ExpandResult, Expanded, FileId, Graph, HashMap, ItemKind, Location,
    MacroAttributes, MacroDefinition, MacroEvent, MacroId, MacroKind, MacroRecord, NameId, NodeId,
    NonZeroU32, Offset, ROOT, Session, Site, Span, Task, macros, paths, source_builtins,
};

#[derive(Clone, Copy)]
pub(super) struct Definition {
    pub(super) key: MacroKey,
    pub(super) root: NameId,
    pub(super) file: Option<FileId>,
    pub(super) attributes: MacroAttributes,
    pub(super) item_scopes: Option<NonZeroU32>,
}

enum MacroLibrary {
    Metadata(usize),
    Host(Box<str>),
}

pub(super) struct Imports<'a> {
    inputs: Option<&'a super::MetadataInputs>,
    pub(super) paths: MacroPaths<'a>,
    registered: HashMap<MacroKey, MacroId>,
    source_root: Option<MacroKey>,
    prelude: Option<MacroKey>,
    implicit_macro_use: Option<MacroKey>,
    // Extern crates participate in the macro-use prelude even under an alias.
    // Resolve lazily so that only the selected macro body needs decoding.
    macro_use: Vec<(MacroLibrary, Option<Vec<Box<str>>>)>,
}

impl<'a> Imports<'a> {
    pub(super) fn new(
        inputs: Option<&'a super::MetadataInputs>,
        graph: &Graph,
    ) -> WireResult<Self> {
        let paths = inputs
            .map(MacroPaths::build)
            .transpose()?
            .unwrap_or_default();
        let provider = graph.implicit_source_provider();
        let source_root = provider.and_then(|identity| inputs?.macro_source_root(identity));
        let standard_root = provider
            .filter(|_| graph.implicit_standard_library())
            .and_then(|identity| inputs?.standard_library(identity));
        let implicit_macro_use = standard_root.or(source_root);
        let prelude =
            implicit_macro_use.and_then(|root| paths.module_in(root, graph.edition().prelude()));
        Ok(Self {
            inputs,
            paths,
            registered: HashMap::default(),
            macro_use: Vec::new(),
            source_root,
            implicit_macro_use,
            prelude,
        })
    }

    pub(super) fn add_macro_use(
        &mut self,
        unit: &super::load::File,
        name: Span,
        group: Option<crate::token_tree::TreeId>,
        provider: &mut dyn super::ExpansionProvider,
    ) {
        let alias = unit.source.spelling(name);
        let library = if let Some(krate) = self.krate(alias) {
            MacroLibrary::Metadata(krate)
        } else if provider
            .proc_macros()
            .is_some_and(|hosts| hosts.contains(alias))
        {
            MacroLibrary::Host(alias.into())
        } else {
            return;
        };
        let names = group.map(|id| {
            unit.arena
                .forest
                .group_contents(id)
                .filter_map(|(_, token)| {
                    let text = unit.source.spelling(token.span);
                    (text != ",").then(|| Box::from(text.trim_start_matches("r#")))
                })
                .collect()
        });
        self.macro_use.push((library, names));
    }

    pub(super) fn krate(&self, alias: &str) -> Option<usize> {
        self.inputs?.macro_crate(alias)
    }
}

impl MacroAttributes {
    fn permissions(self) -> u8 {
        u8::from(self.permissions.atomic)
            | (self.permissions.wide_float << 1)
            | (u8::from(self.permissions.trait_alias) << 3)
            | (self.permissions.callable_abis << 4)
            | (u8::from(self.local_inner) << 6)
    }

    fn from_permissions(bits: u8) -> Self {
        Self {
            exported: true,
            local_inner: bits & (1 << 6) != 0,
            macro_use: false,
            permissions: super::MacroPermissions {
                atomic: bits & 1 != 0,
                wide_float: (bits >> 1) & 3,
                trait_alias: bits & (1 << 3) != 0,
                callable_abis: (bits >> 4) & 3,
            },
            builtin: None,
            opaque_items: None,
        }
    }
}

pub(in crate::names) fn crate_index(name: &str) -> Option<usize> {
    name.strip_prefix("$crate#")?.parse().ok()
}

const MODERN_MACRO: u8 = 0x80;

impl Expanded {
    pub(in crate::names) fn write_macro(
        &self,
        graph: &Graph,
        def: DefId,
        exports: &Exports,
        out: &mut Writer,
    ) -> WireResult<()> {
        let Some(site) = graph.def(def).site else {
            // A re-exported procedural macro names its host. Its frame has no
            // builtin, permissions or rules.
            let identity = graph
                .procedural_macros
                .as_ref()
                .and_then(|macros| macros.get(&def))
                .ok_or("metadata macro has no definition site")?;
            out.byte(0);
            out.byte(0);
            out.string("")?;
            return out.string(identity);
        };
        let file = graph.modules.file(site.file);
        let builtin = self
            .attributes
            .get(&site)
            .and_then(|attrs| attrs.builtin)
            .map_or(0, super::source_builtins::SourceBuiltin::wire);
        let (rules, modern) = if builtin != 0 {
            (None, false)
        } else {
            let (capture, matcher, modern) = match graph.item_kind_at(site) {
                Some(ItemKind::MacroRules(capture)) => (*capture, None, false),
                Some(ItemKind::MacroDeclaration(matcher, capture)) => {
                    (*capture, matcher.map(|matcher| matcher.get() - 1), true)
                }
                _ => return Err("metadata macro has no declarative rules"),
            };
            let capture_span = |capture| {
                let group = file.arena.captures[capture as usize].start;
                file.arena.forest.nodes[group as usize].span
            };
            let mut span = capture_span(capture);
            if let Some(matcher) = matcher {
                span.start = capture_span(matcher).start;
            }
            (Some(span), modern)
        };
        let permissions = self
            .macro_attributes(site)
            .unwrap_or_default()
            .permissions();
        out.byte(builtin);
        out.byte(permissions | if modern { MODERN_MACRO } else { 0 });
        out.string(rules.map_or("", |rules| file.source.spelling(rules)))?;
        if let Some(module) = graph.opaque_macro_module(def) {
            let mut scopes = graph.module_ancestors(module);
            out.word(0);
            out.count((graph.modules.get(module).depth as usize + 1) * 4)?;
            scopes.try_for_each(|module| {
                let def = graph
                    .modules
                    .get(module)
                    .definition
                    .ok_or("macro scope has no definition")?;
                out.word(
                    exports
                        .ordinal(def)
                        .ok_or("metadata macro scope is missing")?,
                );
                Ok(())
            })?;
        }
        let edition = self.origin_edition(
            graph,
            Location {
                file: site.file,
                offset: file.span(site.node).start,
            },
        );
        if edition != graph.edition() {
            out.word(MACRO_EDITION);
            out.byte(edition as u8);
        }
        if let Some(rules) = rules.filter(|_| self.foreign_editions) {
            self.write_token_editions(graph, site.file, rules, edition, out);
        }
        for feature in self.internal_features.get(&site).into_iter().flatten() {
            out.string(feature)?;
        }
        Ok(())
    }

    fn write_token_editions(
        &self,
        graph: &Graph,
        file: FileId,
        rules: Span,
        edition: crate::edition::Edition,
        out: &mut Writer,
    ) {
        let origins = &self.origins[file.index()];
        let first = origins.partition_point(|origin| origin.span.end <= rules.start);
        let mut header = None;
        let mut count = 0u32;
        for origin in origins[first..]
            .iter()
            .take_while(|origin| origin.span.start < rules.end)
        {
            let start = rules.start.max(origin.span.start);
            let selected = self.origin_edition(
                graph,
                Location {
                    file,
                    offset: start,
                },
            );
            if selected != edition {
                header.get_or_insert_with(|| {
                    out.word(TOKEN_EDITIONS);
                    let count_at = out.0.len();
                    out.word(0);
                    count_at
                });
                out.word(start - rules.start);
                out.word(rules.end.min(origin.span.end) - rules.start);
                out.byte(selected as u8);
                count += 1;
            }
        }
        if let Some(at) = header {
            out.0[at..at + 4].copy_from_slice(&count.to_le_bytes());
        }
    }

    pub(in crate::names) fn imported_root(&self, file: FileId, span: Span) -> Option<NameId> {
        let context = self
            .physical(Location {
                file,
                offset: span.start,
            })
            .1;
        let selected = self.calls.get(context.checked_sub(1)? as usize)?.selected;
        let MacroKind::Imported(index) = self.records[selected as usize].kind else {
            return None;
        };
        let definition = self.imported_definitions[index as usize];
        Some(definition.root)
    }

    pub(in crate::names) fn permits_feature(
        &self,
        file: FileId,
        offset: Offset,
        feature: &str,
    ) -> bool {
        if self.internal_features.is_empty() && self.imported_features.is_empty() {
            return false;
        }
        let (_, context) = self.physical(Location { file, offset });
        let Some(call) = context
            .checked_sub(1)
            .and_then(|index| self.calls.get(index as usize))
        else {
            return false;
        };
        let grants = match self.records[call.selected as usize].kind {
            MacroKind::Declarative { site, .. } | MacroKind::SourceBuiltin { site, .. } => {
                self.internal_features.get(&site).map(Vec::as_slice)
            }
            MacroKind::Imported(index) => self.imported_features.get(&index).map(Box::as_ref),
            MacroKind::Builtin(_) | MacroKind::Procedural(_) => None,
        };
        grants.is_some_and(|grants| {
            grants
                .binary_search_by(|name| name.as_ref().cmp(feature))
                .is_ok()
        })
    }

    pub(in crate::names) fn macro_uses<'a>(
        &'a self,
        graph: &'a Graph,
    ) -> impl Iterator<Item = (Site, Offset, DefId)> + 'a {
        self.calls.iter().filter_map(|call| {
            let def = match self.records[call.selected as usize].kind {
                MacroKind::Declarative { site, .. } | MacroKind::SourceBuiltin { site, .. } => {
                    self.macro_definitions.get(&site).copied().flatten()?
                }
                MacroKind::Imported(index) => {
                    let key = self.imported_definitions[index as usize].key;
                    graph.metadata.as_ref()?.macro_definition(key)
                }
                MacroKind::Builtin(_) | MacroKind::Procedural(_) => return None,
            };
            Some((call.site, call.original.start, def))
        })
    }
}

impl Session<'_> {
    pub(super) fn metadata_source_macro(&mut self, name: &str) -> Option<MacroId> {
        let key = self
            .imported
            .paths
            .lookup_in(self.imported.source_root?, [], name)?;
        self.register_metadata_macro(key)
    }

    pub(super) fn prelude_macro(&mut self, name: NameId, kind: ProcKind) -> Option<MacroId> {
        let spelling = self.graph.names.get(name);
        for (library, filter) in self.imported.macro_use.iter().rev() {
            if filter
                .as_ref()
                .is_some_and(|names| !names.iter().any(|n| &**n == spelling))
            {
                continue;
            }
            match library {
                MacroLibrary::Host(krate) => {
                    if let Some(entry) = self.provider.proc_macros()?.entry(krate, spelling, kind) {
                        return self.procedural_id(name, entry);
                    }
                }
                MacroLibrary::Metadata(krate) => {
                    if let Some(key) = self.imported.paths.lookup(*krate, [], spelling) {
                        return if kind == ProcKind::Bang {
                            self.register_metadata_macro(key)
                        } else {
                            self.metadata_host(key, kind)
                        };
                    }
                }
            }
        }
        if kind != ProcKind::Bang {
            return None;
        }
        // Explicit imports and the edition prelude take priority over
        // macros from the injected extern crate. no_core injects neither.
        let owner = self.imported.prelude;
        owner
            .and_then(|owner| self.metadata_module_macro(owner, name))
            .or_else(|| self.metadata_module_macro(self.imported.implicit_macro_use?, name))
    }

    pub(super) fn metadata_module_macro(
        &mut self,
        owner: MacroKey,
        name: NameId,
    ) -> Option<MacroId> {
        let key = self
            .imported
            .paths
            .lookup_in(owner, [], self.graph.names.get(name))?;
        self.register_metadata_macro(key)
    }

    pub(super) fn imported_module_path(
        &self,
        owner: MacroKey,
        names: &[NameId],
    ) -> Option<MacroKey> {
        self.imported
            .paths
            .module_in(owner, names.iter().map(|&name| self.graph.names.get(name)))
    }

    pub(super) fn opaque_imported_macro(
        &mut self,
        context: Context,
        names: &[NameId],
    ) -> Option<paths::Resolved> {
        let (definition, scopes) = self
            .expansion
            .imported_item_scope(self.expansion.context_record(context)?)?;
        let (&name, mut modules) = names.split_last()?;
        let mut ordinal = scopes[0];
        if let Some(&first) = modules.first() {
            match self.graph.names.get(first) {
                "crate" => {
                    ordinal = 0;
                    modules = &modules[1..];
                }
                "self" | "super" => {
                    if self.graph.names.get(first) == "self" {
                        modules = &modules[1..];
                    }
                    let parents = modules
                        .iter()
                        .take_while(|&&name| self.graph.names.get(name) == "super")
                        .count();
                    let Some(&owner) = scopes.get(parents) else {
                        return Some(paths::Resolved::Unresolved);
                    };
                    ordinal = owner;
                    modules = &modules[parents..];
                }
                prefix if crate_index(prefix).is_some() => return None,
                _ => {}
            }
        }
        let selected = self
            .imported
            .paths
            .lookup_in(
                MacroKey {
                    ordinal,
                    ..definition.key
                },
                modules.iter().map(|&name| self.graph.names.get(name)),
                self.graph.names.get(name),
            )
            .and_then(|key| self.register_metadata_macro(key));
        Some(selected.map_or(paths::Resolved::Unresolved, paths::Resolved::Macro))
    }

    pub(super) fn imported_builtin_authorized(&self, index: u32) -> bool {
        let key = self.expansion.imported_definitions[index as usize].key;
        self.imported.inputs.is_some_and(|inputs| {
            inputs.macro_source_provider(key, &self.graph.source_options.sysroot)
        })
    }

    pub(super) fn imported_derive(
        &self,
        index: u32,
    ) -> WireResult<(Option<source_builtins::SourceBuiltin>, Option<&str>)> {
        let definition = self.expansion.imported_definitions[index as usize];
        let inputs = self.imported.inputs.ok_or("missing macro metadata")?;
        if !inputs.macro_source_provider(definition.key, &self.graph.source_options.sysroot) {
            return Err("derive must come from the selected source provider");
        }
        let builtin = definition.attributes.builtin;
        let member = matches!(builtin, Some(source_builtins::SourceBuiltin::DeriveClone))
            .then(|| {
                inputs.macro_role_name(definition.key, super::super::source_bindings::Role::CloneFn)
            })
            .flatten();
        Ok((builtin, member))
    }

    pub(super) fn imported_has_role(
        &self,
        index: u32,
        role: super::super::source_bindings::Role,
    ) -> bool {
        let definition = self.expansion.imported_definitions[index as usize];
        self.imported
            .inputs
            .is_some_and(|inputs| inputs.macro_has_role(definition.key, role))
    }

    pub(super) fn metadata_macro(
        &mut self,
        krate: usize,
        modules: &[NameId],
        name: NameId,
    ) -> Option<MacroId> {
        let key = self.imported.paths.lookup(
            krate,
            modules.iter().map(|&module| self.graph.names.get(module)),
            self.graph.names.get(name),
        )?;
        self.register_metadata_macro(key)
    }

    pub(super) fn register_metadata_macro(&mut self, key: MacroKey) -> Option<MacroId> {
        if let Some(&id) = self.imported.registered.get(&key) {
            return Some(id);
        }
        let (name, frame) = self.imported.inputs?.macro_frame(key).ok()?;
        if frame.procedural.is_some() {
            let id = self.metadata_host(key, crate::procedural::Kind::Bang)?;
            self.imported.registered.insert(key, id);
            return Some(id);
        }
        let name = self.graph.names.intern(name);
        let root = self.graph.names.intern(&format!("$crate#{}", key.krate));
        let id = MacroId::try_from(self.expansion.records.len()).ok()?;
        let index = u32::try_from(self.expansion.imported_definitions.len()).ok()?;
        let mut attributes = MacroAttributes::from_permissions(frame.permissions);
        attributes.builtin = source_builtins::SourceBuiltin::from_wire(frame.builtin);
        let scopes: Box<_> = frame.item_scopes().collect();
        let item_scopes = if scopes.is_empty() {
            None
        } else {
            let group = u32::try_from(self.expansion.imported_item_scopes.len() + 1).ok()?;
            self.expansion.imported_item_scopes.push(scopes);
            NonZeroU32::new(group)
        };
        self.expansion.imported_definitions.push(Definition {
            key,
            root,
            file: None,
            attributes,
            item_scopes,
        });
        let features: Box<[_]> = frame.features.iter().copied().map(Box::from).collect();
        if !features.is_empty() {
            self.expansion.imported_features.insert(index, features);
        }
        self.expansion.records.push(MacroRecord {
            name,
            module: ROOT,
            context: 0,
            introduction: 0,
            kind: MacroKind::Imported(index),
        });
        self.rules.push(None);
        self.imported.registered.insert(key, id);
        Some(id)
    }

    /// Selects the `kind` entry of a procedural macro that a dependency
    /// re-exports, from the host the frame names.
    pub(super) fn metadata_host(
        &mut self,
        key: MacroKey,
        kind: crate::procedural::Kind,
    ) -> Option<MacroId> {
        let (name, frame) = self.imported.inputs?.macro_frame(key).ok()?;
        let entry = self
            .provider
            .proc_macros()?
            .identity_entry(frame.procedural?, name, kind)?;
        let name = self.graph.names.intern(name);
        self.procedural_id(name, entry)
    }

    pub(super) fn expand_imported(
        &mut self,
        task: Task,
        context: Context,
        capture: u32,
        selected: MacroId,
        index: u32,
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        let definition = self.expansion.imported_definitions[index as usize];
        if definition.file.is_none() {
            let inputs = self
                .imported
                .inputs
                .ok_or(Missing("imported macro inputs"))?;
            let offset = self.expansion.calls[context as usize - 1].original.start;
            let error = |message| self.error(task.site.file, offset, message, Some(context));
            let (_, frame) = inputs.macro_frame(definition.key).map_err(error)?;
            if frame.builtin != 0 {
                let builtin = source_builtins::SourceBuiltin::from_wire(frame.builtin)
                    .ok_or_else(|| error("invalid metadata builtin macro"))?;
                let sysroot = &self.graph.source_options.sysroot;
                let selected = if matches!(builtin, source_builtins::SourceBuiltin::StdPanic) {
                    inputs.std_macro_provider(definition.key, sysroot)
                } else {
                    inputs.macro_source_provider(definition.key, sysroot)
                };
                if !selected {
                    return Err(error(
                        "builtin macro must come from the selected source provider",
                    ));
                }
                return self.source_builtin(task, context, capture, builtin);
            }
            let mut source = Source::from_bytes_in(frame.rules.as_bytes().to_vec(), frame.edition)
                .map_err(|_| error("invalid metadata macro source"))?;
            let foreign = frame.edition != self.graph.edition() || !frame.token_editions.is_empty();
            for (span, edition) in frame.token_editions {
                source.record_token_edition(span, edition);
            }
            let forest =
                Forest::collect(&source).map_err(|_| error("invalid metadata macro tokens"))?;
            let mut roots = forest.roots();
            let Some((first, first_tree)) = roots.next() else {
                return Err(error("missing metadata macro body"));
            };
            let modern = frame.permissions & MODERN_MACRO != 0;
            let (form, (group, tree)) =
                if modern && matches!(first_tree.kind, TreeKind::Group(Delimiter::Paren)) {
                    (
                        macros::RuleForm::Single(first),
                        roots
                            .next()
                            .ok_or_else(|| error("missing metadata macro body"))?,
                    )
                } else if modern {
                    (macros::RuleForm::Arms, (first, first_tree))
                } else {
                    (macros::RuleForm::Legacy, (first, first_tree))
                };
            if !matches!(tree.kind, TreeKind::Group(_))
                || roots.next().is_some()
                || modern && !matches!(tree.kind, TreeKind::Group(Delimiter::Brace))
            {
                return Err(error("invalid metadata macro body"));
            }
            let (rules, _) = MacroDefinition::compile(
                &source,
                &forest,
                (group, form, frame.edition),
                Span {
                    start: first_tree.span.start,
                    end: tree.span.end,
                },
                self.expansion.records[selected as usize].name,
                &mut self.graph.names,
            )
            .map_err(|_| {
                self.error(
                    task.site.file,
                    offset,
                    "invalid metadata macro rules",
                    Some(context),
                )
            })?;
            self.expansion.foreign_editions |= foreign;
            let requested = format!(
                "<macro {}:{}>",
                definition.key.krate, definition.key.ordinal
            );
            let file = self
                .graph
                .modules
                .add_macro_source(source, requested.into());
            self.expansion.origins.push(Vec::new());
            self.expansion.imported_definitions[index as usize].file = Some(file);
            self.rules[selected as usize] = Some(Box::new(rules));
        }
        self.declarative(task, context, capture, selected)
    }
}
