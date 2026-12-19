use crate::fasthash::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use crate::cfg::Options;
use crate::literal::{self, Literal, StringKind};
use crate::parser;
use crate::source::{Missing, Source, Span};
use crate::syntax::configuration::{Configuration, ConfigurationCheckpoint, NameAttribute};
use crate::syntax::items::ItemKind;
use crate::syntax::{Arena, ArenaCheckpoint, Children, NodeId, Syntax};

use super::{Error, FileId, ModuleId, NameId, Names, ROOT, Result, ScopeId, Site};

pub(crate) struct Input {
    pub(crate) requested: PathBuf,
    pub(crate) canonical: Option<PathBuf>,
    pub(crate) source: Source,
}

pub(crate) trait SourceProvider {
    fn canonical_path(&mut self, requested: &Path) -> io::Result<Option<PathBuf>>;
    fn read(&mut self, canonical: &Path) -> io::Result<Vec<u8>>;
}

pub(crate) trait ExpansionProvider: SourceProvider {
    fn read_resource(&mut self, requested: &Path) -> io::Result<Vec<u8>>;
    fn environment(&mut self, name: &str) -> Environment;
    fn proc_macros(&mut self) -> Option<&mut dyn crate::procedural::Hosts> {
        None
    }
}

pub(crate) enum Environment {
    Value(String),
    Absent,
    NonUnicode,
}

#[derive(Default)]
pub(super) struct Modules {
    pub(super) files: Vec<File>,
    pub(super) records: Vec<Module>,
    pub(super) children: HashMap<(ModuleId, NodeId), ModuleId>,
    pub(super) no_std: bool,
    pub(super) no_main: bool,
    pub(super) directories: Vec<Directories>,
    pub(super) parsed_files: HashMap<PathBuf, FileId>,
}

impl Modules {
    pub(super) fn file(&self, id: FileId) -> &File {
        &self.files[id.index()]
    }

    pub(super) fn get(&self, id: ModuleId) -> &Module {
        &self.records[id.index()]
    }
}

pub(super) struct File {
    pub(super) source: Source,
    pub(super) arena: Arena,
    pub(super) configuration: Configuration,
    names: Vec<Option<NameId>>,
    pub(super) expansion: Option<Box<ExpansionFile>>,
}

pub(super) struct ExpansionFile {
    pub(super) requested: PathBuf,
    pub(super) physical_end: u32,
    pub(super) root: NodeId,
    pub(super) events: Vec<parser::MacroEvent>,
    pub(super) template: Option<parser::MacroSite>,
    pub(super) caller_lines: std::sync::OnceLock<Box<super::types::caller::Lines>>,
    canonical_file: Option<FileId>,
    physical: Option<Box<PhysicalSyntax>>,
}

// The physical tables form stable prefixes. Expansion appends to them and
// overwrites only the original invocation slots and their activity bits.
struct PhysicalSyntax {
    arena: ArenaCheckpoint,
    configuration: ConfigurationCheckpoint,
    invocations: Vec<PhysicalInvocation>,
}

struct PhysicalInvocation {
    node: NodeId,
    span: Span,
    path: NodeId,
    capture: u32,
}

impl File {
    pub(super) fn include_template(
        source: Source,
        requested: PathBuf,
        site: parser::MacroSite,
        options: &Options,
        names: &mut Names,
        atomic: bool,
    ) -> std::result::Result<Self, crate::source::Diagnostic> {
        let (arena, root, configuration, events) =
            parser::parse_include(&source, site, options, atomic)?;
        let physical_end = source.len();
        let mut file = Self {
            source,
            arena,
            configuration,
            names: Vec::new(),
            expansion: Some(Box::new(ExpansionFile {
                requested,
                physical_end,
                caller_lines: std::sync::OnceLock::new(),
                root,
                events,
                template: Some(site),
                canonical_file: None,
                physical: None,
            })),
        };
        file.intern_generated(names);
        Ok(file)
    }
    pub(super) fn expanded(&self) -> std::result::Result<&ExpansionFile, Missing> {
        self.expansion
            .as_deref()
            .ok_or(Missing("file expansion state"))
    }

    fn instantiate(&self, requested: PathBuf) -> Result<Self> {
        let origin = self.expanded()?;
        let physical = origin
            .physical
            .as_ref()
            .ok_or(Missing("canonical module syntax"))?;
        let source = self.source.prefix(origin.physical_end);
        let mut arena = self.arena.copy_prefix(&physical.arena);
        let mut names = self.names[..physical.arena.nodes].to_vec();
        for &PhysicalInvocation {
            node,
            span,
            path,
            capture,
        } in &physical.invocations
        {
            arena.restore_invocation(node, span, path, capture);
            names[node.index()] = None;
        }
        Ok(Self {
            source,
            arena,
            configuration: self.configuration.copy_prefix(&physical.configuration),
            names,
            expansion: Some(Box::new(ExpansionFile {
                requested,
                physical_end: origin.physical_end,
                caller_lines: std::sync::OnceLock::new(),
                root: origin.root,
                events: origin.events.clone(),
                template: None,
                canonical_file: origin.canonical_file,
                physical: None,
            })),
        })
    }

    pub(super) fn unwrap(&self, node: NodeId) -> Option<NodeId> {
        self.configuration.active_node(&self.arena, node)
    }

    pub(super) fn name(&self, node: NodeId) -> NameId {
        let Some(name) = self.names[node.index()] else {
            unreachable!("node {node:?} has no parsed name");
        };
        name
    }

    pub(super) fn span(&self, node: NodeId) -> Span {
        self.arena.node(node).span
    }

    pub(super) fn intern_generated(&mut self, interner: &mut Names) {
        self.intern_appended(interner, |_| false, |_| None);
    }

    pub(super) fn intern_appended(
        &mut self,
        interner: &mut Names,
        provisional: impl Fn(Span) -> bool,
        imported_root: impl Fn(Span) -> Option<NameId>,
    ) {
        self.names.reserve(self.arena.len() - self.names.len());
        for index in self.names.len()..self.arena.len() {
            let node = self.arena.node(NodeId::new(index));
            let span = match node.kind {
                Syntax::Name => Some(node.span),
                Syntax::CrateRoot => {
                    self.names
                        .push(imported_root(node.span).or_else(|| interner.find("crate")));
                    continue;
                }
                Syntax::Binding { name, .. } | Syntax::Receiver(_, name) => Some(name),
                _ => None,
            };
            self.names.push(span.map(|span| {
                let spelling = self.source.spelling(span);
                if provisional(span) {
                    interner.intern_provisional(spelling)
                } else {
                    interner.intern(spelling)
                }
            }));
        }
    }

    pub(super) fn replace(&mut self, node: NodeId, replacement: NodeId, path: NodeId) -> Result {
        let metadata = self
            .expansion
            .as_mut()
            .ok_or(Missing("file expansion state"))?;
        if let Some(physical) = metadata.physical.as_mut()
            && node.index() < physical.arena.nodes
            && path.index() < physical.arena.nodes
        {
            let original = self.arena.node(node);
            let Syntax::Macro(_, capture) = original.kind else {
                return Err(Missing("original macro invocation").into());
            };
            physical.invocations.push(PhysicalInvocation {
                node,
                span: original.span,
                path,
                capture,
            });
        }
        self.arena.replace(node, replacement);
        self.names[node.index()] = self.names[replacement.index()];
        Ok(())
    }
}

impl ExpansionFile {
    pub(super) fn physical_file(&self, instance: FileId) -> FileId {
        self.canonical_file.unwrap_or(instance)
    }

    pub(super) fn finish(&mut self) {
        self.events = Vec::new();
        self.physical = None;
    }
}

pub(super) struct Module {
    pub(super) name: NameId,
    pub(super) file: FileId,
    pub(super) parent: Option<ModuleId>,
    pub(super) scope: Option<ScopeId>,
    pub(super) declaration: Option<Site>,
    pub(super) items: Children,
    pub(super) no_prelude: bool,
    pub(super) depth: u32,
    pub(super) subtree_end: u32,
    pub(super) definition: Option<super::DefId>,
}

#[derive(Clone, Default)]
pub(super) struct Settings {
    path: Option<(u32, Option<u32>)>,
    no_std: bool,
    no_main: bool,
    no_prelude: bool,
}

impl Settings {
    pub(super) fn observe(&mut self, attribute: NameAttribute) {
        match attribute {
            NameAttribute::NoStd => self.no_std = true,
            NameAttribute::NoMain => self.no_main = true,
            NameAttribute::NoImplicitPrelude => self.no_prelude = true,
            NameAttribute::Path(offset, token) => {
                self.path.get_or_insert((offset, token));
            }
            _ => {}
        }
    }

    fn path(&self, file: &File, file_id: FileId) -> Result<Option<PathBuf>> {
        let Some((offset, token)) = self.path else {
            return Ok(None);
        };
        let invalid = || Error::new(file_id, offset, "path attribute requires a string literal");
        let token = token.ok_or_else(invalid)?;
        match literal::decode(
            &file.source,
            file.arena
                .forest
                .nodes
                .get(token as usize)
                .and_then(super::super::token_tree::Tree::lexed)
                .ok_or(Missing("module path token"))?,
        )
        .map_err(|error| Error::syntax(file_id, error))?
        {
            Some(Literal::String(StringKind::Utf8, bytes)) => {
                let path = std::str::from_utf8(&bytes).map_err(|_| Missing("UTF-8 module path"))?;
                Ok(Some(PathBuf::from(path)))
            }
            _ => Err(invalid()),
        }
    }
}

#[derive(Clone)]
struct Shape {
    settings: Settings,
    items: Children,
    first: Option<usize>,
    declarations: Vec<Declaration>,
}

#[derive(Clone)]
struct Declaration {
    node: NodeId,
    name: Span,
    items: Option<Children>,
    settings: Settings,
    in_block: bool,
    first: Option<usize>,
    next: Option<usize>,
}

enum Container {
    Module(usize),
    Block,
}

fn parse(
    input: Source,
    options: &Options,
    file: FileId,
    names: &mut Names,
    requested: Option<(&Path, bool)>,
) -> Result<(File, NodeId)> {
    let map_error = |error| match requested {
        Some((path, _)) => Error::syntax(file, error).with_path(path),
        None => Error::syntax(file, error),
    };
    let (mut arena, root, configuration, expansion) = if let Some((requested, atomic)) = requested {
        let (arena, root, config, events) =
            parser::parse_expanding_crate(&input, options, atomic).map_err(map_error)?;
        let expansion = Box::new(ExpansionFile {
            requested: requested.to_owned(),
            physical_end: input.len(),
            caller_lines: std::sync::OnceLock::new(),
            root,
            events,
            template: None,
            canonical_file: Some(file),
            physical: None,
        });
        (arena, root, config, Some(expansion))
    } else {
        let (arena, root, config) =
            parser::parse_named_crate(&input, options).map_err(map_error)?;
        (arena, root, config, None)
    };
    // The parser emits an `@` binding after its subpattern. Merge those
    // bindings by spelling offset without sorting the ordinary name stream.
    let mut heads = arena
        .at_bindings
        .take()
        .ok_or(Missing("parsed pattern bindings"))?;
    heads.sort_unstable_by_key(|&node| arena.node(node).span.start);
    let mut heads = heads
        .into_iter()
        .map(|node| {
            let Syntax::Binding { name, .. } = arena.node(node).kind else {
                unreachable!()
            };
            (node, name)
        })
        .peekable();
    let mut node_names = vec![None; arena.len()];
    for (id, node) in arena.nodes() {
        let (name, receiver) = match node.kind {
            Syntax::Name => (node.span, false),
            Syntax::Binding {
                name,
                subpattern: None,
                ..
            } => (name, false),
            Syntax::Receiver(_, lifetime) => (lifetime, true),
            _ => continue,
        };
        while let Some((node, span)) = heads.next_if(|(_, span)| span.start < name.start) {
            node_names[node.index()] = Some(names.intern(input.spelling(span)));
        }
        node_names[id.index()] = Some(names.intern(input.spelling(name)));
        if receiver {
            names.intern("self");
        }
    }
    for (node, span) in heads {
        node_names[node.index()] = Some(names.intern(input.spelling(span)));
    }
    let is_module = file.index() != 0;
    let mut file = File {
        source: input,
        arena,
        configuration,
        names: node_names,
        expansion,
    };
    if let Some(expansion) = file.expansion.as_mut().filter(|_| is_module) {
        expansion.physical = Some(Box::new(PhysicalSyntax {
            arena: file.arena.checkpoint(),
            configuration: file.configuration.checkpoint(),
            invocations: Vec::new(),
        }));
    }
    Ok((file, root))
}

fn shape(file: &File, root: NodeId) -> Result<Shape> {
    let root = file.unwrap(root);
    let mut settings = HashMap::<NodeId, Settings>::default();
    for &(node, attribute) in &file.configuration.name_attributes {
        if let Some(node) = file.unwrap(node) {
            settings.entry(node).or_default().observe(attribute);
        }
    }
    let mut shape = Shape {
        items: root.map_or_else(Children::default, |root| {
            let Syntax::Crate(items) = file.arena.node(root).kind else {
                unreachable!()
            };
            items
        }),
        settings: root
            .and_then(|root| settings.remove(&root))
            .unwrap_or_default(),
        first: None,
        declarations: Vec::new(),
    };
    if !file
        .arena
        .items
        .records
        .iter()
        .any(|item| matches!(item.kind, ItemKind::Module(..)))
    {
        return Ok(shape);
    }
    // Parents follow their children in the arena. In reverse order, their
    // spans delimit the active inline module or block for each declaration.
    let mut stack = Vec::<(u32, Container)>::new();
    for (id, node) in file.arena.nodes().rev() {
        if !matches!(node.kind, Syntax::Block(..) | Syntax::Item(..))
            || !file.configuration.is_active(id)
        {
            continue;
        }
        while stack
            .last()
            .is_some_and(|(start, _)| node.span.start <= *start)
        {
            stack.pop();
        }
        let (item, in_block) = match node.kind {
            Syntax::Block(..) => {
                stack.push((node.span.start, Container::Block));
                continue;
            }
            Syntax::Item(item, _) => {
                let item = &file.arena.items.records[item.0 as usize];
                (item, matches!(stack.last(), Some((_, Container::Block))))
            }
            _ => unreachable!(),
        };
        let ItemKind::Module(_, items) = item.kind else {
            continue;
        };
        let index = shape.declarations.len();
        let first = match stack
            .iter()
            .rev()
            .find_map(|(_, container)| match *container {
                Container::Module(index) => Some(index),
                Container::Block => None,
            }) {
            Some(index) => &mut shape.declarations[index].first,
            None => &mut shape.first,
        };
        let next = first.replace(index);
        shape.declarations.push(Declaration {
            node: id,
            name: item.name.ok_or(Missing("module name"))?,
            items,
            in_block,
            first: None,
            next,
            settings: settings.remove(&id).unwrap_or_default(),
        });
        if items.is_some() {
            stack.push((node.span.start, Container::Module(index)));
        }
    }
    Ok(shape)
}

#[derive(Clone)]
pub(super) struct Directories {
    normal: PathBuf,
    explicit: PathBuf,
    pub(super) include: Option<u32>,
}

struct Frame {
    module: ModuleId,
    file: FileId,
    directories: Directories,
    next: Option<usize>,
    active_file: Option<FileId>,
}

pub(super) fn load(
    root: Input,
    provider: &mut impl SourceProvider,
    options: &Options,
    names: &mut Names,
    expanding: bool,
) -> Result<Modules> {
    let root_name = names.intern("crate");
    let root_id = FileId::new(0);
    let (file, root_node) = parse(
        root.source,
        options,
        root_id,
        names,
        expanding.then_some((&root.requested, false)),
    )?;
    let root_shape = shape(&file, root_node)?;
    let atomic = file.configuration.atomic_feature;
    if expanding {
        for builtin in super::expansion::BUILTINS {
            names.intern(builtin);
        }
    }
    let mut modules = Modules {
        no_std: root_shape.settings.no_std,
        no_main: root_shape.settings.no_main,
        ..Modules::default()
    };
    modules.files.push(file);
    modules.records.push(Module {
        name: root_name,
        file: root_id,
        scope: None,
        parent: None,
        declaration: None,
        items: root_shape.items,
        no_prelude: root_shape.settings.no_prelude,
        depth: 0,
        subtree_end: 0,
        definition: None,
    });
    let mut cache = HashMap::default();
    if let Some(canonical) = root.canonical {
        cache.insert(canonical, root_id);
    }
    let mut active = HashSet::from_iter([root_id]);
    let dir = directory(&root.requested).to_owned();
    let mut stack = vec![Frame {
        module: ROOT,
        file: root_id,
        next: root_shape.first,
        active_file: Some(root_id),
        directories: Directories::new(dir, None),
    }];
    if expanding {
        modules.directories.push(stack[0].directories.clone());
    }
    let mut shapes = vec![root_shape];
    let mut explicit_paths = HashMap::<(FileId, NodeId), PathBuf>::default();
    let mut directory_names = Names::default();
    while let Some(frame) = stack.last_mut() {
        let Some(index) = frame.next else {
            if let Some(canonical_file) = frame.active_file {
                active.remove(&canonical_file);
            }
            let end = u32::try_from(modules.records.len())
                .map_err(|_| Missing("representable module index"))?;
            modules.records[frame.module.index()].subtree_end = end;
            stack.pop();
            continue;
        };
        let decl = &shapes[frame.file.index()].declarations[index];
        frame.next = decl.next;
        let file = modules.file(frame.file);
        let raw = file.source.spelling(decl.name);
        let name = if expanding {
            root_name
        } else {
            names.intern(raw)
        };
        let path_name = if expanding {
            let id = directory_names.intern(raw);
            directory_names.get(id)
        } else {
            names.get(name)
        };
        let explicit = if decl.settings.path.is_some() {
            use std::collections::hash_map::Entry;
            Some(match explicit_paths.entry((frame.file, decl.node)) {
                Entry::Occupied(entry) => entry.into_mut().as_path(),
                Entry::Vacant(entry) => entry
                    .insert(
                        decl.settings
                            .path(file, frame.file)?
                            .ok_or(Missing("explicit module path"))?,
                    )
                    .as_path(),
            })
        } else {
            None
        };
        let site = Site {
            file: frame.file,
            node: decl.node,
        };
        let id = ModuleId::new(modules.records.len());
        let parent = frame.module;
        let no_prelude = modules.get(parent).no_prelude || decl.settings.no_prelude;
        let (child, items, no_prelude) = if let Some(items) = decl.items {
            (
                Frame {
                    module: id,
                    file: frame.file,
                    directories: frame.directories.inline(path_name, explicit),
                    next: decl.first,
                    active_file: None,
                },
                items,
                no_prelude,
            )
        } else {
            let offset = decl.name.start;
            let error = |message| Error::new(site.file, offset, message);
            let ModuleSource {
                requested,
                canonical,
                directories,
            } = frame.directories.resolve(
                provider,
                site,
                offset,
                path_name,
                explicit,
                decl.in_block,
            )?;
            let (file_id, canonical_file) = if let Some(&id) = cache.get(&canonical) {
                if active.contains(&id) {
                    return Err(error("circular module file inclusion"));
                }
                if expanding {
                    let alias = FileId::new(modules.files.len());
                    let unit = modules.file(id).instantiate(requested.clone())?;
                    modules.files.push(unit);
                    shapes.push(shapes[id.index()].clone());
                    (alias, id)
                } else {
                    (id, id)
                }
            } else {
                let id = FileId::new(modules.files.len());
                let bytes = provider.read(&canonical).map_err(|e| {
                    Error::new(
                        site.file,
                        decl.name.start,
                        format!("reading module source: {e}"),
                    )
                })?;
                let source = Source::from_bytes_in(bytes, modules.files[0].source.edition())
                    .map_err(|e| Error::source(id, e))?;
                let (file, root) = parse(
                    source,
                    options,
                    id,
                    names,
                    expanding.then_some((&requested, atomic)),
                )?;
                shapes.push(shape(&file, root)?);
                modules.files.push(file);
                cache.insert(canonical, id);
                (id, id)
            };
            if !active.insert(canonical_file) {
                return Err(error("circular module file inclusion"));
            }
            let shape = &shapes[file_id.index()];
            (
                Frame {
                    module: id,
                    file: file_id,
                    directories,
                    next: shape.first,
                    active_file: Some(canonical_file),
                },
                shape.items,
                no_prelude || shape.settings.no_prelude,
            )
        };
        modules.records.push(Module {
            name,
            file: child.file,
            parent: Some(parent),
            scope: None,
            declaration: Some(site),
            items,
            no_prelude,
            depth: modules.get(parent).depth + 1,
            subtree_end: 0,
            definition: None,
        });
        modules.children.insert((parent, site.node), id);
        if expanding {
            modules.directories.push(child.directories.clone());
        }
        stack.push(child);
    }
    if expanding {
        modules.parsed_files = cache;
    }
    Ok(modules)
}

fn directory(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new(""))
}

fn locate(
    provider: &mut (impl SourceProvider + ?Sized),
    path: &Path,
    site: Site,
    offset: u32,
) -> Result<Option<PathBuf>> {
    provider
        .canonical_path(path)
        .map_err(|e| Error::new(site.file, offset, format!("locating module source: {e}")))
}

struct ModuleSource {
    requested: PathBuf,
    canonical: PathBuf,
    directories: Directories,
}

impl Directories {
    fn new(dir: PathBuf, include: Option<u32>) -> Self {
        Self {
            normal: dir.clone(),
            explicit: dir,
            include,
        }
    }

    pub(super) fn included(path: &Path, context: u32) -> Self {
        Self::new(directory(path).to_owned(), Some(context))
    }

    fn inline(&self, name: &str, explicit: Option<&Path>) -> Self {
        let dir = explicit.map_or_else(|| self.normal.join(name), |path| self.explicit.join(path));
        Self::new(dir, self.include)
    }

    // A #[path] inside a file is relative to that file's location. An
    // unannotated child of foo.rs instead starts in foo/. Keep both paths
    // even when several declarations share a canonical source file.
    fn resolve(
        &self,
        provider: &mut (impl SourceProvider + ?Sized),
        site: Site,
        offset: u32,
        name: &str,
        explicit: Option<&Path>,
        in_block: bool,
    ) -> Result<ModuleSource> {
        let error = |message| Error::new(site.file, offset, message);
        if let Some(path) = explicit {
            let requested = self.explicit.join(path);
            let canonical = locate(provider, &requested, site, offset)?
                .ok_or_else(|| error("module source file not found"))?;
            let directories = Self::new(directory(&requested).to_owned(), None);
            return Ok(ModuleSource {
                requested,
                canonical,
                directories,
            });
        }
        if in_block {
            return Err(error("file module in a block requires #[path]"));
        }
        if !name.is_ascii() {
            return Err(error("non-ASCII file module requires #[path]"));
        }
        let normal = self.normal.join(name);
        let short = self.normal.join(format!("{name}.rs"));
        let long = normal.join("mod.rs");
        let (requested, canonical) = match (
            locate(provider, &short, site, offset)?,
            locate(provider, &long, site, offset)?,
        ) {
            (Some(_), Some(_)) => return Err(error("module has both name.rs and name/mod.rs")),
            (Some(canonical), None) => (short, canonical),
            (None, Some(canonical)) => (long, canonical),
            (None, None) => return Err(error("module source file not found")),
        };
        let directories = Self {
            normal,
            explicit: directory(&requested).to_owned(),
            include: None,
        };
        Ok(ModuleSource {
            requested,
            canonical,
            directories,
        })
    }
}

impl Modules {
    pub(super) fn add_macro_source(&mut self, source: Source, requested: PathBuf) -> FileId {
        let mut arena = Arena::default();
        let span = Span {
            start: 0,
            end: source.len(),
        };
        let root = arena.push(span, Syntax::Expansion(Children::default(), None));
        let file = FileId::new(self.files.len());
        self.files.push(File {
            source,
            arena,
            configuration: Configuration::default(),
            names: Vec::new(),
            expansion: Some(Box::new(ExpansionFile {
                requested,
                physical_end: span.end,
                root,
                events: Vec::new(),
                caller_lines: std::sync::OnceLock::new(),
                template: Some(parser::MacroSite::Items(parser::ItemOwner::Free)),
                canonical_file: None,
                physical: None,
            })),
        });
        file
    }

    pub(super) fn finish_expansion(&mut self) -> Result {
        self.directories = Vec::new();
        self.parsed_files = HashMap::default();
        for file in &mut self.files {
            file.expansion
                .as_mut()
                .ok_or(Missing("file expansion state"))?
                .finish();
        }
        Ok(())
    }

    pub(super) fn add_generated(
        &mut self,
        parent: ModuleId,
        site: Site,
        (directories, settings, in_block): (Directories, Settings, bool),
        provider: &mut dyn ExpansionProvider,
        options: &Options,
        names: &mut Names,
    ) -> Result<ModuleId> {
        let file = self.file(site.file);
        let Syntax::Item(id, _) = file.arena.node(site.node).kind else {
            unreachable!()
        };
        let item = &file.arena.items.records[id.0 as usize];
        let ItemKind::Module(_, items) = item.kind else {
            unreachable!()
        };
        let word = item.name.ok_or(Missing("module name"))?;
        let name = names.intern(file.source.spelling(word));
        let explicit = settings.path(file, site.file)?;
        let error = |message: &str| Error::new(site.file, word.start, message);
        let no_prelude = self.get(parent).no_prelude || settings.no_prelude;
        let (file, dirs, items, no_prelude) = if let Some(items) = items {
            let dirs = directories.inline(names.get(name), explicit.as_deref());
            (site.file, dirs, items, no_prelude)
        } else {
            let ModuleSource {
                requested,
                canonical,
                directories: dirs,
            } = directories.resolve(
                provider,
                site,
                word.start,
                names.get(name),
                explicit.as_deref(),
                in_block,
            )?;
            let file = if let Some(&base) = self.parsed_files.get(&canonical) {
                let mut ancestor = Some(parent);
                while let Some(id) = ancestor {
                    let record = self.get(id);
                    if self.file(record.file).expanded()?.canonical_file == Some(base) {
                        return Err(error("circular module file inclusion"));
                    }
                    ancestor = record.parent;
                }
                let file = FileId::new(self.files.len());
                let alias = self.file(base).instantiate(requested.clone())?;
                self.files.push(alias);
                file
            } else {
                let file = FileId::new(self.files.len());
                let bytes = provider.read(&canonical).map_err(|cause| {
                    Error::new(
                        site.file,
                        word.start,
                        format!("reading module source: {cause}"),
                    )
                })?;
                let source = Source::from_bytes_in(bytes, self.files[0].source.edition())
                    .map_err(|cause| Error::source(file, cause))?;
                let atomic = self.files[0].configuration.atomic_feature;
                let (unit, _) = parse(source, options, file, names, Some((&requested, atomic)))?;
                self.files.push(unit);
                self.parsed_files.insert(canonical, file);
                file
            };
            let unit = self.file(file);
            let source_root = unit.expanded()?.root;
            let root = unit.unwrap(source_root);
            let items = root.map_or_else(Children::default, |root| {
                let Syntax::Crate(items) = unit.arena.node(root).kind else {
                    unreachable!()
                };
                items
            });
            let local_no_prelude =
                unit.configuration
                    .name_attributes
                    .iter()
                    .any(|&(owner, attr)| {
                        owner == source_root && matches!(attr, NameAttribute::NoImplicitPrelude)
                    });
            (file, dirs, items, no_prelude || local_no_prelude)
        };
        let id = ModuleId::new(self.records.len());
        self.records.push(Module {
            name,
            file,
            parent: Some(parent),
            scope: None,
            declaration: Some(site),
            items,
            no_prelude,
            depth: self.get(parent).depth + 1,
            subtree_end: 0,
            definition: None,
        });
        self.children.insert((parent, site.node), id);
        self.directories.push(dirs);
        Ok(id)
    }
}
