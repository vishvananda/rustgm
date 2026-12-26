use crate::source::Missing;
mod allocator;
mod assembly;
mod builtins;
mod cfg_select;
mod concat_bytes;
mod derives;
mod diagnostic_values;
mod format_macro;
mod format_plan;
mod forwarded_fragments;
mod history;
mod hygiene;
pub(super) mod imported;
mod include;
mod mismatch;
mod panic_macro;
mod paths;
mod procedural;
pub(super) mod source_builtins;
mod stringify;
mod test_attributes;
mod test_harness;
mod textual;

use crate::fasthash::HashSet;
use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Write};
use std::path::Path;

use crate::lexer::{Kind as TokenKind, Lexed, Token};
use crate::macros::{self, Definition as MacroDefinition, Input as MacroInput, Piece};
use crate::parser::{self, FragmentScratch, MacroEvent, MacroSite};
use crate::source::Span;
use crate::syntax::configuration::NameAttribute;
use crate::syntax::items::ItemKind;

use self::builtins::Builtin;
pub(in crate::names) use self::test_harness::HARNESS_MAIN;
use self::textual::{Snapshot, Textual};
use super::{
    Access, Binding, DefId, Diagnostic, Environment, Error, ErrorSubject, ExpansionProvider,
    FileId, Graph, HashMap, Input, Kind, MetadataInputs, ModuleId, Modules, NameId, Names,
    Namespace, NodeId, NonZeroU32, Offset, Options, ROOT, Result, ScopeFlags, ScopeId, Site,
    SourceOptions, Syntax, collect, load, metadata, source_bindings,
};

pub(super) const BUILTINS: [&str; 12] = [
    "cfg",
    "line",
    "column",
    "file",
    "module_path",
    "stringify",
    "concat",
    "compile_error",
    "env",
    "include_str",
    "include_bytes",
    "include",
];

type Context = u32;
type MacroId = u32;
type ExpandResult<T> = std::result::Result<T, ExpansionError>;

#[derive(Debug)]
pub(crate) struct ExpansionError {
    error: Error,
    trace: Vec<DiagnosticContext>,
}

#[derive(Clone, Debug)]
enum DiagnosticContext {
    Expansion(String),
    PriorWarning(String),
}

impl ExpansionError {
    pub(crate) fn is_internal(&self) -> bool {
        self.error.is_internal()
    }

    pub(super) fn has_message(&self, message: &str) -> bool {
        self.error.message == message
    }

    /// Where the diagnostic points in its crate's source; none for an
    /// internal error.
    pub(crate) fn source_position(&self) -> Option<super::SourcePosition<'_>> {
        self.error.source_position()
    }

    /// The diagnostic's message, without its position or expansion trace.
    pub(crate) fn message(&self) -> &str {
        self.error.message()
    }

    pub(super) fn with_prior_warning(mut self, message: String) -> Self {
        self.trace.push(DiagnosticContext::PriorWarning(message));
        self
    }

    pub(crate) fn report(&self, mut out: impl std::io::Write) -> std::io::Result<()> {
        for context in &self.trace {
            if let DiagnosticContext::PriorWarning(message) = context {
                writeln!(out, "{message}")?;
            }
        }
        writeln!(out, "ERROR: {self}")
    }
}

impl From<Missing> for ExpansionError {
    #[cold]
    fn from(missing: Missing) -> Self {
        Error::from(missing).into()
    }
}

// The source and graph limits have already been enforced. A compiler index
// that still cannot fit its representation is an implementation failure.
impl From<std::num::TryFromIntError> for ExpansionError {
    #[cold]
    fn from(_: std::num::TryFromIntError) -> Self {
        Error::internal("integer exceeds compiler representation").into()
    }
}

impl From<Error> for ExpansionError {
    fn from(error: Error) -> Self {
        Self {
            error,
            trace: Vec::new(),
        }
    }
}

impl fmt::Display for ExpansionError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(out)?;
        for context in &self.trace {
            if let DiagnosticContext::Expansion(frame) = context {
                write!(out, "\n  {frame}")?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Location {
    file: FileId,
    offset: Offset,
}

#[derive(Clone, Copy)]
struct Origin {
    span: Span,
    file: FileId,
    source: Span,
    context: Option<NonZeroU32>,
    include: Option<NonZeroU32>,
}

impl Origin {
    fn source_at(self, offset: Offset) -> Location {
        let delta = offset - self.span.start;
        let length = self.source.end - self.source.start;
        Location {
            file: self.file,
            offset: self.source.start + delta.min(length.saturating_sub(1)),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct MacroAttributes {
    pub(super) exported: bool,
    local_inner: bool,
    pub(super) macro_use: bool,
    permissions: MacroPermissions,
    builtin: Option<source_builtins::SourceBuiltin>,
    opaque_items: Option<bool>,
}

#[derive(Clone, Copy, Default)]
struct MacroPermissions {
    atomic: bool,
    wide_float: u8,
    trait_alias: bool,
    callable_abis: u8,
}

struct MacroRecord {
    name: NameId,
    module: ModuleId,
    context: Context,
    introduction: Context,
    kind: MacroKind,
}

enum MacroKind {
    Declarative {
        site: Site,
        span: Span,
        rule_count: u32,
        local_inner: bool,
        opaque_items: bool,
    },
    Builtin(Builtin),
    SourceBuiltin {
        site: Site,
        span: Span,
        builtin: source_builtins::SourceBuiltin,
    },
    Imported(u32),
    Procedural(crate::procedural::EntryKey),
}

struct Invocation {
    parent: Context,
    selected: MacroId,
    site: Site,
    original: Span,
    generated: Span,
    rule: Option<NonZeroU32>,
    parser_calls: u32,
}

#[derive(Default)]
pub(super) struct Expanded {
    pub(super) global_allocator: bool,
    records: Vec<MacroRecord>,
    calls: Vec<Invocation>,
    origins: Vec<Vec<Origin>>,
    foreign_editions: bool,
    pub(super) legacy_or_patterns: Vec<(FileId, Offset)>,
    attributes: HashMap<Site, MacroAttributes>,
    pub(super) language_values: HashMap<(Site, u32), NodeId>,
    /// Expanded symbol attribute values, by item and first value token.
    pub(super) linkage_values: HashMap<(Site, u32), NodeId>,
    pub(super) optional_environment: HashMap<Site, bool>,
    textual_imports: HashMap<Site, Site>,
    macro_definitions: HashMap<Site, Option<DefId>>,
    imported_definitions: Vec<imported::Definition>,
    internal_features: HashMap<Site, Vec<Box<str>>>,
    pub(super) derived_items: HashMap<Site, Vec<NodeId>>,
    pub(super) assignment_patterns: Option<Box<HashSet<Site>>>,
    pub(super) language_names: HashMap<(FileId, Offset), super::source_bindings::Role>,
    pub(super) format_constructors: HashMap<(FileId, Offset), crate::syntax::Children>,
    pub(super) inline_assembly: Vec<std::sync::Arc<crate::assembly::template::Template>>,
    imported_features: HashMap<u32, Box<[Box<str>]>>,
    imported_item_scopes: Vec<Box<[u32]>>,
    module_intervals: Vec<(u32, u32)>,
    captures: usize,
    pub(super) test_import: Option<NameId>,
    pub(super) test_definition: Option<DefId>,
    pub(super) test_attribute_used: bool,
    pub(super) duplicate_test_attributes: Vec<(FileId, Offset)>,
    pub(super) expression_macro_semicolons: Vec<(FileId, Offset)>,
    pub(super) source_prelude: Option<(Site, Option<ModuleId>)>,
    pub(super) superseded_preludes: Vec<Site>,
    pub(super) define_opaque_attributes: Option<Box<super::resolve::alias_attributes::Attributes>>,
    hygiene: hygiene::Hygiene,
    proc_macros: Option<Box<procedural::Provenance>>,
}

impl Expanded {
    fn origin_edition(&self, graph: &Graph, location: Location) -> crate::edition::Edition {
        if !self.foreign_editions {
            return graph.edition();
        }
        let unit = graph.modules.file(location.file);
        let recorded = unit.source.token_edition(location.offset);
        if recorded != unit.source.edition() {
            return recorded;
        }
        let (physical, _) = self.physical(location);
        graph
            .modules
            .file(physical.file)
            .source
            .token_edition(physical.offset)
    }

    pub(super) fn record_desugared_source(&mut self, file: FileId, span: Span, source: Span) {
        self.origins[file.index()].push(Origin {
            span,
            file,
            source,
            context: None,
            include: None,
        });
    }

    fn source_builtin(&self, id: MacroId) -> Option<source_builtins::SourceBuiltin> {
        match self.records[id as usize].kind {
            MacroKind::SourceBuiltin { builtin, .. } => Some(builtin),
            MacroKind::Imported(index) => {
                self.imported_definitions[index as usize].attributes.builtin
            }
            _ => None,
        }
    }

    fn standard_builtin(&self, id: MacroId) -> Option<Builtin> {
        use source_builtins::SourceBuiltin::Standard;
        match self.records[id as usize].kind {
            MacroKind::Builtin(builtin)
            | MacroKind::SourceBuiltin {
                builtin: Standard(builtin),
                ..
            } => Some(builtin),
            MacroKind::Imported(index) => {
                match self.imported_definitions[index as usize].attributes.builtin {
                    Some(Standard(builtin)) => Some(builtin),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub(super) fn macro_attributes(&self, site: Site) -> Option<MacroAttributes> {
        self.attributes.get(&site).copied()
    }

    pub(super) fn record_macro_def(&mut self, site: Site, def: DefId) {
        if let Some(entry) = self.macro_definitions.get_mut(&site) {
            *entry = Some(def);
        }
    }

    pub(super) fn textual_import(&self, site: Site) -> Option<DefId> {
        let declaration = self.textual_imports.get(&site)?;
        self.macro_definitions.get(declaration).copied().flatten()
    }

    pub(super) fn permits(&self, ancestor: ModuleId, descendant: ModuleId) -> bool {
        let (start, end) = self.module_intervals[ancestor.index()];
        (start..end).contains(&self.module_intervals[descendant.index()].0)
    }

    fn index_modules(&mut self, modules: &Modules) -> ExpandResult<()> {
        let count = modules.records.len();
        let mut first = vec![None; count];
        let mut next = vec![None; count];
        for index in (1..count).rev() {
            let parent = modules.records[index]
                .parent
                .ok_or(Missing("enclosing module"))?
                .index();
            next[index] = first[parent].replace(index);
        }
        self.module_intervals.resize(count, (0, 0));
        let mut pending = vec![(0, false)];
        let mut time = 0;
        while let Some((index, leaving)) = pending.pop() {
            if leaving {
                self.module_intervals[index].1 = time;
                if let Some(sibling) = next[index] {
                    pending.push((sibling, false));
                }
            } else {
                self.module_intervals[index].0 = time;
                time += 1;
                pending.push((index, true));
                if let Some(child) = first[index] {
                    pending.push((child, false));
                }
            }
        }
        Ok(())
    }

    pub(super) fn macro_count(&self) -> usize {
        self.records.len()
    }

    // Zero denotes the physical source. Store the next one-based index
    // only after proving it fits the invocation table's representation.
    fn next_context(&self) -> ExpandResult<Context> {
        Ok(Context::try_from(self.calls.len() + 1)?)
    }

    pub(super) fn invocation_count(&self) -> usize {
        self.calls.len()
    }

    pub(super) fn capture_count(&self) -> usize {
        self.captures
    }

    fn origin(&self, location: Location) -> Option<&Origin> {
        let origins = self.origins.get(location.file.index())?;
        if location.offset < origins.first()?.span.start {
            return None;
        }
        let index = origins.partition_point(|origin| origin.span.start <= location.offset);
        origins
            .get(index.checked_sub(1)?)
            .filter(|origin| location.offset < origin.span.end)
    }

    pub(super) fn invocation_at(&self, file: FileId, offset: Offset) -> Option<(FileId, Offset)> {
        let origin = self.origin(Location { file, offset })?;
        if let Some(context) = origin.include.or(origin.context) {
            let call = &self.calls[context.get() as usize - 1];
            return Some((call.site.file, call.original.start));
        }
        // Forwarded macro-argument and desugared tokens inherit lint levels
        // and dead-code parentage from their caller-side source location.
        let loc = origin.source_at(offset);
        (loc.file != file || loc.offset != offset).then_some((loc.file, loc.offset))
    }

    /// Reports whether the item at `site` was introduced by an external macro
    /// or derive rather than hand-written or expanded by a local macro.
    pub(in crate::names) fn item_from_external_macro(&self, graph: &Graph, site: Site) -> bool {
        let Some(origins) = self.origins.get(site.file.index()) else {
            return false;
        };
        let file = graph.modules.file(site.file);
        let span = file.span(site.node);
        let header_end = match graph.syntax(site) {
            Syntax::Item(id, _) => file.arena.items.records[id.0 as usize]
                .name
                .map_or(span.end, |name| name.start)
                .clamp(span.start, span.end),
            _ => span.end,
        };
        let first = origins.partition_point(|origin| origin.span.end <= span.start);
        for origin in &origins[first..] {
            if origin.span.start >= header_end {
                break;
            }
            if self.token_from_external_macro(site.file, origin.span.start) {
                return true;
            }
        }
        false
    }

    fn token_from_external_macro(&self, file: FileId, offset: Offset) -> bool {
        if self.generated_by_derive(file, offset) {
            return true;
        }
        let (_, context) = self.physical(Location { file, offset });
        let Some(call) = context
            .checked_sub(1)
            .and_then(|index| self.calls.get(index as usize))
        else {
            return false;
        };
        matches!(
            self.records[call.selected as usize].kind,
            MacroKind::Imported(_) | MacroKind::Procedural(_)
        )
    }

    fn physical(&self, mut location: Location) -> (Location, Context) {
        let mut context = None;
        while let Some(origin) = self.origin(location) {
            context = context.or(origin.context);
            location = origin.source_at(location.offset);
        }
        (location, context.map_or(0, NonZeroU32::get))
    }

    fn marked_origin(&self, mut location: Location) -> Option<(Context, Location)> {
        while let Some(origin) = self.origin(location) {
            location = origin.source_at(location.offset);
            if let Some(context) = origin.context {
                return Some((context.get(), location));
            }
        }
        None
    }

    fn context_at(&self, location: Location) -> Context {
        self.marked_origin(location)
            .map_or(0, |(context, _)| context)
    }

    pub(super) fn outer_call_site(&self, mut file: FileId, mut offset: Offset) -> (FileId, Offset) {
        while let Some(origin) = self.origin(Location { file, offset }) {
            if let Some(context) = origin.context {
                let call = &self.calls[context.get() as usize - 1];
                (file, offset) = (call.site.file, call.original.start);
            } else {
                let delta = offset - origin.span.start;
                (file, offset) = (
                    origin.file,
                    origin.source.start
                        + delta.min((origin.source.end - origin.source.start).saturating_sub(1)),
                );
            }
        }
        (file, offset)
    }

    fn allows_atomic_at(&self, file: FileId, offset: Offset) -> bool {
        self.allowance_at(file, offset)
            .is_some_and(|attrs| attrs.permissions.atomic)
    }

    pub(super) fn allows_wide_float_at(&self, file: FileId, offset: Offset, flag: u8) -> bool {
        self.allowance_at(file, offset)
            .is_some_and(|attrs| attrs.permissions.wide_float & flag != 0)
    }

    pub(super) fn allows_trait_alias_at(&self, file: FileId, offset: Offset) -> bool {
        self.allowance_at(file, offset)
            .is_some_and(|attrs| attrs.permissions.trait_alias)
    }

    pub(super) fn allows_callable_abi_at(&self, file: FileId, offset: Offset, flag: u8) -> bool {
        self.allowance_at(file, offset)
            .is_some_and(|attrs| attrs.permissions.callable_abis & flag != 0)
    }

    fn allowance_at(&self, file: FileId, offset: Offset) -> Option<MacroAttributes> {
        let (_, context) = self.physical(Location { file, offset });
        if context == 0 {
            return None;
        }
        let selected = self.calls[context as usize - 1].selected;
        match self.records[selected as usize].kind {
            MacroKind::Declarative { site, .. } | MacroKind::SourceBuiltin { site, .. } => {
                self.macro_attributes(site)
            }
            MacroKind::Builtin(_) | MacroKind::Procedural(_) => None,
            MacroKind::Imported(index) => {
                Some(self.imported_definitions[index as usize].attributes)
            }
        }
    }

    fn within(&self, mut context: Context, ancestor: Context) -> bool {
        while context > ancestor {
            context = self.calls[context as usize - 1].parent;
        }
        context == ancestor
    }

    pub(super) fn diagnostic(
        &self,
        graph: &Graph,
        error: Error,
        context: Option<Context>,
    ) -> ExpansionError {
        if error.expanded_location || matches!(error.subject, ErrorSubject::Invariant) {
            return error.into();
        }
        let at = Location {
            file: error.file,
            offset: error.offset,
        };
        let (location, origin_context) = self.physical(at);
        let mut context = context
            .or_else(|| self.origin(at)?.include.map(NonZeroU32::get))
            .unwrap_or(origin_context);
        let mut error = if error.is_internal() {
            Error::internal_at(location.file, location.offset, error.message)
        } else {
            Error::new(location.file, location.offset, error.message)
        };
        let mut reported = location;
        let mut trace = Vec::new();
        while context != 0 {
            let call = &self.calls[context as usize - 1];
            let record = &self.records[call.selected as usize];
            let (at, _) = self.physical(Location {
                file: call.site.file,
                offset: call.original.start,
            });
            let name = graph.names.get(record.name);
            let line = match &record.kind {
                MacroKind::Declarative { site, span, .. }
                | MacroKind::SourceBuiltin { site, span, .. } => {
                    let (definition, _) = self.physical(Location {
                        file: site.file,
                        offset: span.start,
                    });
                    format!(
                        "in macro {name} at file {}: {}; defined at file {}: {}",
                        at.file, at.offset, definition.file, definition.offset
                    )
                }
                MacroKind::Builtin(_) => format!(
                    "in macro {name} at file {}: {}; builtin",
                    at.file, at.offset
                ),
                MacroKind::Procedural(entry) => {
                    let Some((path, span, _)) = self
                        .proc_macros
                        .as_ref()
                        .and_then(|macros| macros.definitions.get(entry))
                    else {
                        return Missing("procedural macro definition for diagnostic").into();
                    };
                    format!(
                        "in macro {name} at file {}: {}; defined at {}: {}",
                        at.file,
                        at.offset,
                        path.display(),
                        span.start
                    )
                }
                MacroKind::Imported(index) => {
                    let definition = self.imported_definitions[*index as usize];
                    // Tokens copied from an imported rule belong to a
                    // synthetic file. Walk out through imported callers
                    // until we reach source in the consuming crate. Tokens
                    // supplied by the caller keep their own locations.
                    if definition.file == Some(reported.file) {
                        reported = at;
                    }
                    format!(
                        "in macro {name} at file {}: {}; from crate metadata {}",
                        at.file, at.offset, definition.key.krate
                    )
                }
            };
            trace.push(DiagnosticContext::Expansion(line));
            context = call.parent;
        }
        if let Some(file) = graph.modules.files.get(reported.file.index())
            && let Some(source) = &file.expansion
        {
            error.reported = Some(Box::new(super::ReportedSource {
                file: reported.file,
                offset: reported.offset,
                path: source.requested.clone(),
            }));
        }
        ExpansionError { error, trace }
    }

    fn write_macro_history(&self, graph: &Graph, out: &mut impl Write) -> io::Result<()> {
        for (id, record) in self.records.iter().enumerate() {
            write!(
                out,
                "macro {id} name={} module={} context={} introduction={}",
                graph.names.presented_index(record.name)?,
                record.module,
                record.context,
                record.introduction
            )?;
            match &record.kind {
                MacroKind::Declarative {
                    site,
                    rule_count,
                    local_inner,
                    ..
                } => writeln!(
                    out,
                    " source={}:{} rules={} local-inner={local_inner}",
                    site.file, site.node, rule_count
                )?,
                MacroKind::Builtin(builtin) => {
                    writeln!(out, " source=builtin builtin={}", builtin.name())?;
                }
                MacroKind::SourceBuiltin { site, builtin, .. } => writeln!(
                    out,
                    " source={}:{} builtin={}",
                    site.file,
                    site.node,
                    builtin.name()
                )?,
                MacroKind::Procedural(_) => writeln!(out, " source=procedural")?,
                MacroKind::Imported(index) => {
                    let definition = self.imported_definitions[*index as usize];
                    writeln!(
                        out,
                        " source=metadata:{}:{}",
                        definition.key.krate, definition.key.ordinal
                    )?;
                }
            }
        }
        for (id, call) in self.calls.iter().enumerate() {
            write!(
                out,
                "invocation {id} context={} parent={} macro={} source={}:{} original={}:{} generated={}:{} rule=",
                id + 1,
                call.parent,
                call.selected,
                call.site.file,
                call.site.node,
                call.original.start,
                call.original.end,
                call.generated.start,
                call.generated.end
            )?;
            match call.rule {
                Some(rule) => write!(out, "{}", rule.get() - 1)?,
                None => out.write_all(b"builtin")?,
            }
            writeln!(out, " parser-calls={}", call.parser_calls)?;
        }
        Ok(())
    }

    pub(super) fn write_files(&self, graph: &Graph, out: &mut impl Write) -> io::Result<()> {
        writeln!(out, "expanded-crate 1")?;
        self.write_macro_history(graph, out)?;
        for (id, file) in graph.modules.files.iter().enumerate() {
            writeln!(out, "file {id}")?;
            let expansion = file
                .expansion
                .as_ref()
                .ok_or(crate::source::Missing("expanded file"))?;
            if let Some(template) = expansion.template {
                let label = match template {
                    MacroSite::Items(_) => "Items(Module)",
                    MacroSite::Statements => "Statements",
                    _ => "Expression",
                };
                writeln!(out, "include-template {label}")?;
            }
            crate::ast_output::write_expanded(
                out,
                &file.source,
                &file.arena,
                expansion.root,
                &file.configuration,
            )?;
            for origin in &self.origins[id] {
                write!(
                    out,
                    "origin {}:{} source={}:{}:{} context=",
                    origin.span.start,
                    origin.span.end,
                    origin.file,
                    origin.source.start,
                    origin.source.end
                )?;
                if let Some(context) = origin.context {
                    writeln!(out, "{context}")?;
                } else {
                    out.write_all(b"inherit\n")?;
                }
            }
            writeln!(out, "end-file {id}")?;
        }
        Ok(())
    }
}

pub(crate) fn expand(
    input: Input,
    provider: &mut impl ExpansionProvider,
    options: &Options,
    crate_name: Option<&str>,
    metadata: Option<super::MetadataInputs>,
    source_options: SourceOptions,
) -> ExpandResult<Graph> {
    let item_options = provider
        .proc_macros()
        .filter(|hosts| hosts.has_item_macros())
        .map(|_| {
            let mut options = options.clone();
            options.parsing.procedural_items = true;
            options
        });
    let options = item_options.as_ref().unwrap_or(options);
    let mut names = Names::default();
    let modules = load::load(input, provider, options, &mut names, true)?;
    let mut graph = Graph::new(names, modules);
    graph.check_contract_limits(source_options.contract_limits)?;
    graph.source_options = source_options;
    graph.source_options.overflow_checks = options.overflow_checks;
    let (crate_name, recursion_limit) = builtins::crate_settings(&graph, crate_name)?;
    let mut expansion = Expanded {
        origins: (0..graph.modules.files.len()).map(|_| Vec::new()).collect(),
        proc_macros: provider.proc_macros().is_some().then(Box::default),
        ..Expanded::default()
    };
    let internal_features = graph.requests_feature("allow_internal_unstable");
    let imported = imported::Imports::new(metadata.as_ref(), &graph)
        .map_err(|message| Error::new(FileId::new(0), 0, message))?;
    let proc_items = options.parsing.procedural_items.then(Box::default);
    let harness = (options.test_harness() && graph.has_source_sysroot()).then(Box::default);
    let mut opaque = forwarded_fragments::OpaqueStore::default();
    opaque.procedural_items = options.parsing.procedural_items;
    let mut session = Session {
        graph: &mut graph,
        expansion: &mut expansion,
        provider,
        eager: HashMap::default(),
        name_barriers: HashMap::default(),
        value_demands: HashMap::default(),
        diagnostic_values: Vec::new(),
        path_settings: HashMap::default(),
        environment: HashMap::default(),
        resources: HashMap::default(),
        include_templates: HashMap::default(),
        include_requests: HashMap::default(),
        include_paths: HashMap::default(),
        options,
        crate_name,
        recursion_limit,
        matcher: macros::Scratch::default(),
        parser: FragmentScratch::default(),
        opaque,
        mismatch_diagnostics: HashMap::default(),
        definitions: HashMap::default(),
        generated_names: HashSet::default(),
        unqualified_calls: Vec::new(),
        rules: Vec::new(),
        paths: paths::Paths::default(),
        tests: test_attributes::TestAttributes::default(),
        builtin_ids: [None; Builtin::COUNT],
        source_builtins: source_builtins::Bindings::default(),
        derives: derives::Derives::default(),
        allocator_attributes: None,
        harness,
        proc_items,
        internal_features,
        imported,
        scope: Textual::default(),
        modules: vec![ROOT],

        ready: VecDeque::new(),
        work: Vec::new(),
        statement_outputs: Vec::new(),
        tokens: Vec::new(),
        spelling: String::new(),
        line_indices: HashMap::default(),
    };
    if options.body_attributes() || session.proc_items.is_some() {
        session.bootstrap_test_attributes()?;
    }
    session.run()?;
    session.finish_replaced_items();
    session.check_diagnostic_values()?;
    session.finish_statement_outputs();
    if session.graph.has_source_sysroot() {
        session.graph.source_crate_name =
            Some(std::mem::take(&mut session.crate_name).into_boxed_str());
    }
    drop(session);
    if let Some(provenance) = &mut expansion.proc_macros {
        provenance.finish();
    }
    graph.modules.finish_expansion()?;
    expansion.index_modules(&graph.modules)?;
    graph.expansion = Some(expansion);
    let mut resolver = collect::Resolver::new(graph);
    resolver.metadata = metadata;
    if let Err(error) = resolver.run(provider.proc_macros().as_deref()) {
        let graph = &resolver.graph;
        return Err(graph
            .expansion
            .as_ref()
            .ok_or(Missing("expansion state"))?
            .diagnostic(graph, error, None));
    }
    Ok(resolver.graph)
}

#[derive(Clone, Copy)]
struct Event {
    file: FileId,
    context: Context,
    depth: u32,
    action: MacroEvent,
    waiting: Option<NonZeroU32>,
    literal_metadata: bool,
}

#[derive(Clone, Copy)]
struct Task {
    site: Site,
    path: NodeId,
    module: ModuleId,
    grammar: MacroSite,
    parent: Context,
    depth: u32,
    waiting: Option<NonZeroU32>,
    literal_metadata: bool,
    lexical: Snapshot,
}

struct UnqualifiedCall {
    context: Context,
    name: NameId,
    lexical: Snapshot,
}

enum Work {
    Event(Event),
    SourceEvent {
        file: FileId,
        context: Context,
        depth: u32,
        index: usize,
    },
    LeaveModule,
    Resume(Context),
    Deferred(Task),
    Import(paths::Import),
    Glob(paths::Subscription, ModuleId, paths::Member),
    Batch(Task, Vec<Event>),
    LeaveDeferred(u32),
}

struct OutputMarks {
    owners: usize,
    name_attributes: usize,
    body_attributes: usize,
    first_node: usize,
}

fn skip_attributed(events: &mut impl Iterator<Item = MacroEvent>) -> ExpandResult<NodeId> {
    let mut depth = 0;
    for event in events {
        match event {
            MacroEvent::EnterAttributed(..) => depth += 1,
            MacroEvent::ExitAttributed(first) if depth == 0 => return Ok(first),
            MacroEvent::ExitAttributed(_) => depth -= 1,
            _ => {}
        }
    }
    Err(Missing("matching exit for attributed item").into())
}

impl OutputMarks {
    fn new(file: &load::File) -> Self {
        Self {
            owners: file.configuration.owners.len(),
            name_attributes: file.configuration.name_attributes.len(),
            body_attributes: file.configuration.body_attributes.len(),
            first_node: file.arena.len(),
        }
    }
}

struct Session<'a> {
    graph: &'a mut Graph,
    expansion: &'a mut Expanded,
    options: &'a Options,
    provider: &'a mut dyn ExpansionProvider,
    eager: HashMap<Context, builtins::Eager>,
    name_barriers: HashMap<FileId, (Span, Context)>,
    value_demands: HashMap<Site, Vec<diagnostic_values::Demand>>,
    diagnostic_values: Vec<(Site, NodeId)>,
    path_settings: HashMap<Site, load::Settings>,
    environment: HashMap<String, Environment>,
    resources: HashMap<std::path::PathBuf, Vec<u8>>,
    include_templates: HashMap<(std::path::PathBuf, MacroSite), FileId>,
    include_requests: HashMap<std::path::PathBuf, std::path::PathBuf>,
    include_paths: HashMap<Context, std::path::PathBuf>,
    crate_name: String,
    recursion_limit: u32,
    matcher: macros::Scratch,
    parser: FragmentScratch,
    opaque: forwarded_fragments::OpaqueStore,
    mismatch_diagnostics: HashMap<Site, (Offset, crate::token_tree::TreeId)>,
    definitions: HashMap<Site, MacroId>,
    generated_names: HashSet<NameId>,
    unqualified_calls: Vec<UnqualifiedCall>,
    rules: Vec<Option<Box<MacroDefinition>>>,
    paths: paths::Paths,
    tests: test_attributes::TestAttributes,
    builtin_ids: [Option<MacroId>; Builtin::COUNT],
    source_builtins: source_builtins::Bindings,
    derives: derives::Derives,
    allocator_attributes: Option<Box<allocator::Attributes>>,
    harness: Option<Box<test_harness::Harness>>,
    proc_items: Option<Box<procedural::items::Items>>,
    internal_features: bool,
    imported: imported::Imports<'a>,
    scope: Textual,
    modules: Vec<ModuleId>,

    ready: VecDeque<Work>,
    work: Vec<Work>,
    statement_outputs: Vec<Site>,
    tokens: Vec<Lexed>,
    spelling: String,
    line_indices: HashMap<FileId, builtins::LineIndex>,
}

fn finish_statement_output(file: &mut load::File, node: NodeId) {
    let (block, statements, tail) = match file.arena.node(node).kind {
        Syntax::Expansion(statements, tail) => (None, statements, tail),
        Syntax::Block(flavor, statements, tail) => (Some(flavor), statements, tail),
        _ => return,
    };
    if tail.and_then(|tail| file.unwrap(tail)).is_some_and(|tail| {
        !matches!(file.arena.node(tail).kind, Syntax::Expansion(list, None) if list.is_empty())
    }) {
        return;
    }
    let last = file
        .arena
        .children(statements)
        .enumerate()
        .rev()
        .find_map(|(index, outer)| {
            let statement = file.unwrap(outer)?;
            let syntax = file.arena.node(statement).kind;
            let inner = match syntax {
                Syntax::Statement(inner, false) => file.unwrap(inner)?,
                _ => statement,
            };
            let inner_syntax = file.arena.node(inner).kind;
            if matches!(inner_syntax, Syntax::Expansion(list, None) if list.is_empty()) {
                return None;
            }
            Some((index, outer, statement, syntax, inner_syntax))
        });
    let (count, tail) = match last {
        Some((index, outer, statement, Syntax::Statement(inner, false), syntax))
            if !matches!(syntax, Syntax::Expansion(_, None)) =>
        {
            file.arena.set_kind(statement, Syntax::Group(inner));
            (index, Some(outer))
        }
        Some((index, ..)) => (index + 1, None),
        None => (0, None),
    };
    let statements = file.arena.trim_owned_children(statements, count);
    let settled = if let Some(flavor) = block {
        Syntax::Block(flavor, statements, tail)
    } else {
        Syntax::Expansion(statements, tail)
    };
    file.arena.set_kind(node, settled);
}

impl Session<'_> {
    fn finish_statement_outputs(&mut self) {
        // A macro in statement position splices into its caller. Once its
        // nested calls and cfg predicates settle, an empty final expansion
        // may leave the preceding unsuffixed expression as the real tail.
        let mut callers = HashSet::default();
        for Site { file, node } in self.statement_outputs.drain(..).rev() {
            finish_statement_output(&mut self.graph.modules.files[file.index()], node);
            callers.insert(file);
        }
        // The last splice can disappear in an authored block, too. Do
        // this once per affected file, after all nested splices settle.
        for id in callers {
            let file = &mut self.graph.modules.files[id.index()];
            for index in 0..file.arena.len() {
                let node = NodeId::new(index);
                if let Syntax::Block(_, statements, _) = file.arena.node(node).kind
                    && !statements.is_empty()
                {
                    finish_statement_output(file, node);
                }
            }
        }
    }

    fn run(&mut self) -> ExpandResult<()> {
        for index in 0..self.graph.modules.files.len() {
            self.index_attributes(FileId::new(index), 0)?;
        }
        self.register_source_macros()?;
        self.start_test_harness();
        self.file_events(FileId::new(0), 0, 0);
        self.walk()?;
        if let Some((site, None)) = self.expansion.source_prelude {
            let offset = self.graph.modules.file(site.file).span(site.node).start;
            return Err(self.error(
                site.file,
                offset,
                "cannot resolve an early source prelude module",
                None,
            ));
        }
        self.expand_derives()?;
        self.unresolved_item_attribute()?;
        if let Some((file, offset)) = self.tests.unresolved_before_test {
            return Err(self.error(
                file,
                offset,
                "unresolved attribute macro is not in path scope",
                None,
            ));
        }
        self.expand_allocator_attributes()?;
        self.generate_test_harness()?;
        if let Some(task) = self
            .paths
            .unmet()
            .filter(|task| {
                let file = self.graph.modules.file(task.site.file);
                matches!(file.arena.node(task.site.node).kind, Syntax::Macro(path, _) if path == task.path)
            })
            .min_by_key(|task| {
                let file = self.graph.modules.file(task.site.file);
                (task.site.file, file.span(task.site.node).start, task.parent)
            })
        {
            return Err(self.unresolved(task));
        }
        self.validate_unqualified_calls()
    }

    fn validate_unqualified_calls(&self) -> ExpandResult<()> {
        for &UnqualifiedCall {
            context,
            name,
            lexical,
        } in &self.unqualified_calls
        {
            let generated = self.generated_names.contains(&name);
            let local_alias = self.paths.has_local_alias(name);
            if !generated && !local_alias {
                continue;
            }
            let call = &self.expansion.calls[context as usize - 1];
            let Some((selected, scope)) = self.scope.find(lexical, name, |_| true) else {
                continue;
            };
            let introduction = self.expansion.records[selected as usize].introduction;
            let expanded_conflict = introduction != 0
                && !self.expansion.within(call.parent, introduction)
                && self
                    .scope
                    .find(lexical, name, |candidate| {
                        let outside = self.expansion.records[candidate as usize].introduction;
                        !self.expansion.within(outside, introduction)
                    })
                    .is_some();
            let alias_conflict = local_alias
                && self
                    .paths
                    .local_name(
                        self.scope
                            .local_scopes_at(lexical)
                            .take_while(|&block| block != scope),
                        name,
                    )
                    .is_some_and(|candidate| match candidate {
                        paths::Resolved::Macro(other) => other != selected,
                        paths::Resolved::Ambiguous(_) => true,
                        _ => false,
                    });
            if call.selected != selected || expanded_conflict || alias_conflict {
                return Err(self.error(
                    call.site.file,
                    call.original.start,
                    format!("ambiguous macro name `{}`", self.graph.names.get(name)),
                    None,
                ));
            }
        }
        Ok(())
    }

    fn register_source_macros(&mut self) -> ExpandResult<()> {
        let mut pending = vec![(ROOT, FileId::new(0), 0usize)];
        let mut modules = vec![ROOT];
        while let Some((source_module, file, index)) = pending.last_mut() {
            let unit = self.graph.modules.file(*file);
            let Some(event) = unit
                .expansion
                .as_ref()
                .ok_or(Missing("expansion state"))?
                .events
                .get(*index)
                .copied()
            else {
                let source = *source_module;
                if source != ROOT {
                    let finished = modules.pop();
                    debug_assert_eq!(finished, Some(source));
                }
                pending.pop();
                continue;
            };
            *index += 1;
            let module = *modules.last().ok_or(Missing("active expansion module"))?;
            match event {
                MacroEvent::EnterAttributed(owner, _) => {
                    if self.may_replace_item(Site {
                        file: *file,
                        node: owner,
                    })? {
                        let events = &self
                            .graph
                            .modules
                            .file(*file)
                            .expansion
                            .as_ref()
                            .ok_or(Missing("expansion state"))?
                            .events;
                        let mut remaining = events[*index..].iter().copied();
                        skip_attributed(&mut remaining)?;
                        *index = events.len() - remaining.len();
                    }
                }
                MacroEvent::Definition(node) if unit.configuration.is_active(node) => {
                    self.register(Site { file: *file, node }, module, 0)?;
                }
                MacroEvent::Item(node, true) if unit.configuration.is_active(node) => {
                    self.intern_item_name(Site { file: *file, node });
                }

                MacroEvent::EnterModule(node) => {
                    modules.push(
                        self.graph
                            .modules
                            .children
                            .get(&(module, node))
                            .copied()
                            .unwrap_or(module),
                    );
                }
                MacroEvent::ExitModule(_) => {
                    modules.pop();
                }
                MacroEvent::FileModule(node) => {
                    if let Some(&child) = self.graph.modules.children.get(&(module, node)) {
                        let child_file = self.graph.modules.get(child).file;
                        modules.push(child);
                        pending.push((child, child_file, 0));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn file_events(&mut self, file: FileId, context: Context, depth: u32) {
        self.work.push(Work::SourceEvent {
            file,
            context,
            depth,
            index: 0,
        });
    }

    fn consume_item_events(
        &mut self,
        task: Task,
        mut saved: Option<&mut Vec<Event>>,
    ) -> ExpandResult<NodeId> {
        if let Some(Work::SourceEvent { file, index, .. }) = self.work.last_mut() {
            let events = &self
                .graph
                .modules
                .file(*file)
                .expansion
                .as_ref()
                .ok_or(Missing("source expansion events"))?
                .events;
            let mut remaining = events[*index..].iter().copied();
            let first = skip_attributed(&mut remaining)?;
            let end = events.len() - remaining.len();
            if let Some(saved) = saved {
                saved.extend(events[*index..end].iter().copied().map(|event| Event {
                    file: *file,
                    context: task.parent,
                    depth: task.depth,
                    action: event,
                    waiting: task.waiting,
                    literal_metadata: task.literal_metadata,
                }));
            }
            *index = end;
            Ok(first)
        } else {
            skip_attributed(&mut std::iter::from_fn(|| match self.work.pop() {
                Some(Work::Event(event)) => {
                    if let Some(saved) = &mut saved {
                        saved.push(event);
                    }
                    Some(event.action)
                }
                _ => None,
            }))
        }
    }

    fn push_procedural_events(&mut self, task: Task, context: Context, events: Vec<MacroEvent>) {
        self.work.extend(events.into_iter().rev().map(|event| {
            Work::Event(Event {
                file: task.site.file,
                context,
                depth: task.depth + 1,
                action: event,
                waiting: task.waiting,
                literal_metadata: false,
            })
        }));
    }

    fn walk(&mut self) -> ExpandResult<()> {
        while let Some(work) = self.work.pop().or_else(|| self.ready.pop_front()) {
            let (file, context, depth, event, waiting, literal_metadata) = match work {
                Work::Event(Event {
                    file,
                    context,
                    depth,
                    action: event,
                    waiting,
                    literal_metadata,
                }) => (file, context, depth, event, waiting, literal_metadata),
                Work::SourceEvent {
                    file,
                    context,
                    depth,
                    index,
                } => {
                    let events = &self
                        .graph
                        .modules
                        .file(file)
                        .expansion
                        .as_ref()
                        .ok_or(Missing("expansion state"))?
                        .events;
                    let Some(&event) = events.get(index) else {
                        continue;
                    };
                    if index + 1 < events.len() {
                        self.work.push(Work::SourceEvent {
                            file,
                            context,
                            depth,
                            index: index + 1,
                        });
                    }
                    (file, context, depth, event, None, false)
                }
                Work::Resume(context) => {
                    let task = self.eager[&context].task;
                    self.enter_deferred(task)?;
                    self.finish_eager(context)?;
                    continue;
                }
                Work::Deferred(task) => {
                    self.enter_deferred(task)?;
                    if self.resume_attributed_item(task)? {
                        continue;
                    }
                    let file = &mut self.graph.modules.files[task.site.file.index()];
                    // Eager argument parsing can append a nested invocation. Its
                    // `$crate` still belongs to the macro that supplied the token.
                    let expansion = &*self.expansion;
                    file.intern_appended(
                        &mut self.graph.names,
                        |_| false,
                        |span| expansion.imported_root(task.site.file, span),
                    );
                    self.invoke(task)?;
                    continue;
                }
                Work::Glob(subscription, module, name) => {
                    self.propagate_glob(subscription, module, name);
                    continue;
                }
                Work::Import(import) => {
                    self.solve_macro_import(import);
                    continue;
                }
                Work::Batch(task, events) => {
                    self.enter_deferred(task)?;
                    self.work.extend(events.into_iter().map(Work::Event));
                    continue;
                }
                Work::LeaveDeferred(head) => {
                    self.modules.pop();
                    self.scope.restore(head);
                    continue;
                }
                Work::LeaveModule => {
                    self.modules.pop();
                    self.leave_scope()?;
                    continue;
                }
            };
            let module = *self
                .modules
                .last()
                .ok_or(Missing("active expansion module"))?;
            let active = |node| self.graph.modules.file(file).configuration.is_active(node);
            match event {
                MacroEvent::EnterAttributed(owner, grammar) if active(owner) => {
                    let task = Task {
                        site: Site { file, node: owner },
                        path: owner,
                        module,
                        grammar: MacroSite::Items(grammar),
                        parent: context,
                        depth,
                        waiting,
                        literal_metadata,
                        lexical: self.scope.snapshot(),
                    };
                    self.expand_attributed_item(task)?;
                }
                MacroEvent::InvalidItem(node, offset, error) if active(node) => {
                    return Err(self.error(file, offset, error.text(), Some(context)));
                }
                MacroEvent::CheckAttributes(node) => {
                    self.check_non_item_attributes(Task {
                        site: Site { file, node },
                        path: node,
                        module,
                        grammar: MacroSite::Items(parser::ItemOwner::Free),
                        parent: context,
                        depth,
                        waiting,
                        literal_metadata,
                        lexical: self.scope.snapshot(),
                    })?;
                }
                MacroEvent::EnterFunction(node) => {
                    self.remove_test_function(module, Site { file, node });
                    self.scope.enter(true, false)?;
                }
                MacroEvent::EnterModule(node) if active(node) => {
                    let child = self.module_child(module, Site { file, node }, context)?;
                    let import = self
                        .expansion
                        .macro_attributes(Site { file, node })
                        .is_some_and(|attrs| attrs.macro_use);
                    self.scope.enter(false, import)?;
                    self.modules.push(child);
                }
                MacroEvent::ExitModule(node)
                    if active(node)
                        && self.modules.len() > 1
                        && self.graph.modules.get(module).declaration
                            == Some(Site { file, node }) =>
                {
                    self.modules.pop();
                    self.leave_scope()?;
                }
                MacroEvent::ExitScope | MacroEvent::ExitModule(_) => self.leave_scope()?,
                MacroEvent::EnterScope | MacroEvent::EnterModule(_) => {
                    self.scope.enter(true, false)?;
                }
                MacroEvent::FileModule(node) if active(node) => {
                    let site = Site { file, node };
                    let child = self.module_child(module, site, context)?;
                    self.demand_values(site, child, context, depth)?;
                    {
                        let import = self
                            .expansion
                            .macro_attributes(site)
                            .is_some_and(|attrs| attrs.macro_use);
                        let receiving_file = self.graph.modules.get(child).file;
                        self.scope.enter(false, import)?;
                        self.modules.push(child);
                        self.work.push(Work::LeaveModule);
                        self.file_events(receiving_file, context, depth);
                    }
                }
                MacroEvent::Definition(node) if active(node) => {
                    self.definition(Site { file, node }, module, context)?;
                }
                MacroEvent::Item(node, _) if active(node) => {
                    let site = Site { file, node };
                    if self.proc_items.is_some() {
                        self.check_member_attributes(Task {
                            site,
                            path: node,
                            module,
                            grammar: MacroSite::Items(parser::ItemOwner::Free),
                            parent: context,
                            depth,
                            waiting,
                            literal_metadata,
                            lexical: self.scope.snapshot(),
                        })?;
                    }
                    self.item_event(module, site, (context, depth))?;
                    let unit = self.graph.modules.file(file);
                    let Syntax::Item(id, _) = unit.arena.node(node).kind else {
                        unreachable!()
                    };
                    if !matches!(
                        unit.arena.items.records[id.0 as usize].kind,
                        ItemKind::Module(_, None)
                    ) {
                        let owner = self
                            .graph
                            .modules
                            .children
                            .get(&(module, node))
                            .copied()
                            .unwrap_or(module);
                        self.demand_values(site, owner, context, depth)?;
                    }
                }

                MacroEvent::Invocation(node, grammar) if active(node) => {
                    let Syntax::Macro(path, _) =
                        self.graph.modules.file(file).arena.node(node).kind
                    else {
                        unreachable!();
                    };
                    let lexical = self.scope.invocation();
                    self.invoke(Task {
                        site: Site { file, node },
                        path,
                        module,
                        grammar,
                        parent: context,
                        depth,
                        waiting,
                        literal_metadata,
                        lexical,
                    })?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn item_event(
        &mut self,
        module: ModuleId,
        site: Site,
        origin: (Context, u32),
    ) -> ExpandResult<()> {
        self.record_harness_item(site, module);
        let file = self.graph.modules.file(site.file);
        let Syntax::Item(id, _) = file.arena.node(site.node).kind else {
            return Ok(());
        };
        let item = &file.arena.items.records[id.0 as usize];
        if self.graph.has_source_sysroot() || self.proc_items.is_some() {
            self.derives
                .item(site, module, self.scope.snapshot(), origin);
        }
        if self.graph.has_source_sysroot()
            && let Some(attributes) = &mut self.allocator_attributes
        {
            attributes.item(site, module, self.scope.snapshot());
        }
        if let ItemKind::Use(tree) = item.kind {
            self.macro_imports(module, site, tree, item.visibility);
            return Ok(());
        }
        if let ItemKind::ExternCrate(alias) = item.kind {
            let original = item.name.ok_or(Missing("extern crate name"))?;
            let crate_name = file.source.spelling(original);
            if crate_name == "self" {
                if let Some(alias) = alias
                    && file.source.spelling(alias) != "_"
                {
                    let name = self.graph.names.intern(file.source.spelling(alias));
                    self.declare_macro_self(module, site, name);
                }
            } else if matches!(crate_name, "core" | "std")
                || self.imported.krate(crate_name).is_some()
                || self
                    .provider
                    .proc_macros()
                    .is_some_and(|hosts| hosts.contains(crate_name))
            {
                let local = file.source.spelling(alias.unwrap_or(original));
                if local != "_" {
                    let access = self.expansion_access(module, file, item.visibility);
                    let name = self.graph.names.intern(local);
                    let original = self.graph.names.intern(crate_name);
                    self.declare_macro_library(module, name, original, access);
                }
            }
            self.intern_item_name(site);
            return Ok(());
        }
        if matches!(item.kind, ItemKind::Trait { .. } | ItemKind::Impl { .. }) {
            self.graph.names.intern("Self");
        }
        let variants = if let ItemKind::Enum(variants) = item.kind {
            Some(variants)
        } else {
            None
        };
        if item.name.is_some() && !matches!(item.kind, ItemKind::Module(..)) {
            let span = file.span(site.node);
            if let Some(&(call, context)) = self.name_barriers.get(&site.file)
                && span.start <= call.start
                && call.end <= span.end
                && let Some(eager) = self.eager.get_mut(&context)
            {
                eager.names.push(site);
            } else {
                self.intern_item_name(site);
            }
        }
        if let Some(variants) = variants {
            let file = self.graph.modules.file(site.file);
            for node in file
                .arena
                .children(variants)
                .filter_map(|node| file.unwrap(node))
            {
                let Syntax::Variant(id) = file.arena.node(node).kind else {
                    unreachable!()
                };
                let variant = &file.arena.items.variants[id as usize];
                self.graph.names.intern(file.source.spelling(variant.name));
            }
        }
        Ok(())
    }

    fn intern_item_name(&mut self, site: Site) {
        let file = self.graph.modules.file(site.file);
        let Syntax::Item(id, _) = file.arena.node(site.node).kind else {
            unreachable!()
        };
        let item = &file.arena.items.records[id.0 as usize];
        if let Some(span) = item.name {
            let name = file.source.spelling(span);
            let origin = self.expansion.origin(Location {
                file: site.file,
                offset: span.start,
            });
            if name != "_"
                || origin.is_none_or(|span| span.context.is_some() || span.include.is_some())
            {
                self.graph.names.intern(name);
            }
        }
    }

    fn enter_deferred(&mut self, task: Task) -> ExpandResult<()> {
        let head = self.scope.enter_at(task.lexical)?;
        self.modules.push(task.module);
        self.work.push(Work::LeaveDeferred(head));
        Ok(())
    }

    fn module_child(
        &mut self,
        parent: ModuleId,
        site: Site,
        context: Context,
    ) -> ExpandResult<ModuleId> {
        if let Some(&child) = self.graph.modules.children.get(&(parent, site.node)) {
            let file = self.graph.modules.file(site.file);
            let Syntax::Item(id, _) = file.arena.node(site.node).kind else {
                unreachable!()
            };
            let name = file.arena.items.records[id.0 as usize]
                .name
                .ok_or(Missing("macro item name"))?;
            let name = self.graph.names.intern(file.source.spelling(name));
            self.graph.modules.records[child.index()].name = name;
            self.module_member(parent, child, site, name);
            return Ok(child);
        }
        let at = self.graph.modules.file(site.file).span(site.node).start;
        let physical = self
            .expansion
            .physical(Location {
                file: site.file,
                offset: at,
            })
            .0;
        let mut dirs = self.graph.modules.directories[parent.index()].clone();
        if dirs.include != Some(context)
            && let Some(path) = self.include_request_at(context, physical.file)
        {
            dirs = load::Directories::included(path, context);
        }
        let child = self
            .graph
            .modules
            .add_generated(
                parent,
                site,
                (
                    dirs,
                    self.path_settings.remove(&site).unwrap_or_default(),
                    self.scope.local_scopes().next().is_some(),
                ),
                self.provider,
                self.options,
                &mut self.graph.names,
            )
            .map_err(|error| self.expansion.diagnostic(self.graph, error, Some(context)))?;
        if self.expansion.origins.len() < self.graph.modules.files.len() {
            let file = self.graph.modules.get(child).file;
            self.expansion.origins.push(Vec::new());
            self.index_test_attributes(file, 0);
            self.index_harness_tests(file, 0);
            self.index_attributes(file, 0)?;
        }
        let name = self.graph.modules.get(child).name;
        self.module_member(parent, child, site, name);
        Ok(child)
    }

    fn index_attributes(&mut self, file: FileId, start: usize) -> ExpandResult<()> {
        let unit = self.graph.modules.file(file);
        for &(owner, attribute) in &unit.configuration.name_attributes[start..] {
            if let Some(node) = unit.unwrap(owner) {
                if let NameAttribute::MacroMismatch(at, group) = attribute
                    && matches!(unit.arena.node(node).kind, Syntax::Item(id, _)
                        if matches!(unit.arena.items.records[id.0 as usize].kind,
                            ItemKind::MacroRules(_) | ItemKind::MacroDeclaration(..)))
                {
                    self.mismatch_diagnostics
                        .entry(Site { file, node })
                        .or_insert((at, group));
                }
                if matches!(
                    attribute,
                    NameAttribute::Path(..) | NameAttribute::NoImplicitPrelude
                ) {
                    self.path_settings
                        .entry(Site { file, node })
                        .or_default()
                        .observe(attribute);
                }
                if let Some(demand) = diagnostic_values::Demand::attribute(
                    unit,
                    attribute,
                    self.graph.source_provider(),
                ) {
                    self.value_demands
                        .entry(Site { file, node })
                        .or_default()
                        .push(demand);
                }
                if self.graph.has_source_sysroot() || self.proc_items.is_some() {
                    self.derives.attribute(unit, Site { file, node }, attribute);
                }
                if self.graph.has_source_sysroot() {
                    if let NameAttribute::Allocator {
                        offset,
                        error_handler,
                        word,
                    } = attribute
                    {
                        let site = Site { file, node };
                        if !word
                            || !self
                                .allocator_attributes
                                .get_or_insert_with(Box::default)
                                .record(site, offset, error_handler)
                        {
                            return Err(self.error(
                                file,
                                offset,
                                "invalid or repeated allocator attribute",
                                None,
                            ));
                        }
                    }
                    if let NameAttribute::PreludeImport(offset) = attribute
                        && unit.configuration.is_active(owner)
                    {
                        if !self.graph.requests_feature("prelude_import") {
                            return Err(self.error(
                                file,
                                offset,
                                "source prelude requires its own crate prelude_import request",
                                None,
                            ));
                        }
                        let site = Site { file, node };
                        // Index all authored selectors before expansion. Only
                        // the last supplies a scope. Earlier globs must not
                        // also act as ordinary imports in the root module.
                        if let Some((previous, _)) =
                            self.expansion.source_prelude.replace((site, None))
                        {
                            self.expansion.superseded_preludes.push(previous);
                        }
                    }
                }
                if let NameAttribute::SourceBuiltin(offset, group) = attribute {
                    if !self.graph.has_source_sysroot() {
                        continue;
                    }
                    if !self.graph.source_provider()
                        && !self.client_builtin_provider("std")
                        && !self.client_builtin_provider("proc_macro")
                    {
                        return Err(self.error(
                            file,
                            offset,
                            "builtin macro must come from the selected source provider",
                            None,
                        ));
                    }
                    if !matches!(unit.arena.node(node).kind, Syntax::Item(item, _)
                        if matches!(unit.arena.items.records[item.0 as usize].kind,
                            ItemKind::MacroRules(_) | ItemKind::MacroDeclaration(..)))
                    {
                        return Err(self.error(
                            file,
                            offset,
                            "builtin macro attribute requires a macro declaration",
                            None,
                        ));
                    }
                    if self
                        .source_builtins
                        .attributes
                        .insert(Site { file, node }, (offset, group))
                        .is_some()
                    {
                        return Err(self.error(
                            file,
                            offset,
                            "duplicate builtin macro attribute",
                            None,
                        ));
                    }
                    continue;
                }
                if let NameAttribute::DefineOpaque(offset, group) = attribute {
                    self.expansion
                        .define_opaque_attributes
                        .get_or_insert_with(Box::default)
                        .record(Site { file, node }, offset, group);
                    continue;
                }
                if matches!(attribute, NameAttribute::Deprecated { .. })
                    && let Syntax::Item(item, _) = unit.arena.node(node).kind
                    && matches!(
                        unit.arena.items.records[item.0 as usize].kind,
                        ItemKind::MacroRules(_)
                    )
                {
                    self.expansion
                        .macro_definitions
                        .entry(Site { file, node })
                        .or_default();
                }
                let entry = match attribute {
                    NameAttribute::MacroExport(_)
                    | NameAttribute::MacroUse(_)
                    | NameAttribute::MacroTransparency { .. }
                    | NameAttribute::AllowUnstable { .. } => self
                        .expansion
                        .attributes
                        .entry(Site { file, node })
                        .or_default(),
                    _ => continue,
                };
                match attribute {
                    NameAttribute::MacroExport(local_inner) => {
                        entry.exported = true;
                        entry.local_inner |= local_inner;
                    }
                    NameAttribute::MacroUse(group) => {
                        entry.macro_use = true;
                        if let Syntax::Item(id, _) = unit.arena.node(node).kind
                            && let item = &unit.arena.items.records[id.0 as usize]
                            && matches!(item.kind, ItemKind::ExternCrate(_))
                            && let Some(name) = item.name
                        {
                            self.imported
                                .add_macro_use(unit, name, group, self.provider);
                        }
                    }
                    NameAttribute::MacroTransparency { offset, opaque } => {
                        if self.graph.has_source_sysroot() {
                            if !self.graph.requests_feature("rustc_attrs") {
                                return Err(self.error(
                                    file,
                                    offset,
                                    "macro transparency requires the rustc_attrs feature",
                                    None,
                                ));
                            }
                            let Some(opaque) = opaque else {
                                return Err(self.error(
                                    file,
                                    offset,
                                    "invalid macro transparency",
                                    None,
                                ));
                            };
                            entry.opaque_items = Some(opaque);
                        }
                    }
                    NameAttribute::AllowUnstable {
                        features,
                        atomic,
                        wide_float,
                        trait_alias,
                        callable_abis,
                    } => {
                        entry.permissions.atomic |= atomic;
                        entry.permissions.wide_float |= wide_float;
                        entry.permissions.trait_alias |= trait_alias;
                        entry.permissions.callable_abis |= callable_abis;
                        if self.internal_features {
                            let names = unit
                                .arena
                                .forest
                                .group_contents(features)
                                .map(|(_, token)| unit.source.spelling(token.span))
                                .filter(|name| super::api_policy::feature_name(name));
                            let grants = self
                                .expansion
                                .internal_features
                                .entry(Site { file, node })
                                .or_default();
                            grants.extend(names.map(Box::from));
                            grants.sort_unstable();
                            grants.dedup();
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        Ok(())
    }

    fn definition(
        &mut self,
        site: Site,
        module: ModuleId,
        introduction: Context,
    ) -> ExpandResult<()> {
        let (name, id) = self.register(site, module, introduction)?;
        let file = self.graph.modules.file(site.file);
        if let Syntax::Item(item, _) = file.arena.node(site.node).kind
            && let ItemKind::MacroDeclaration(..) = file.arena.items.records[item.0 as usize].kind
        {
            self.declare_macro_member(site, module, name, id);
            return Ok(());
        }
        self.scope.insert(name, id, |scope, name| {
            self.paths
                .wake(paths::Key::Textual(scope, name), &mut self.ready);
        })
    }

    fn leave_scope(&mut self) -> ExpandResult<()> {
        self.scope.exit(|scope, name| {
            self.paths
                .wake(paths::Key::Textual(scope, name), &mut self.ready);
        })
    }

    fn register(
        &mut self,
        site: Site,
        module: ModuleId,
        introduction: Context,
    ) -> ExpandResult<(NameId, MacroId)> {
        let file = self.graph.modules.file(site.file);
        let data = file.arena.node(site.node);
        let span = data.span;
        let Syntax::Item(id, _) = data.kind else {
            unreachable!()
        };
        let item = &file.arena.items.records[id.0 as usize];
        let (form, capture) = match item.kind {
            ItemKind::MacroRules(capture) => (macros::RuleForm::Legacy, capture),
            ItemKind::MacroDeclaration(matcher, capture) => {
                let form = matcher.map_or(macros::RuleForm::Arms, |matcher| {
                    macros::RuleForm::Single(
                        file.arena.captures[(matcher.get() - 1) as usize].start,
                    )
                });
                (form, capture)
            }
            _ => unreachable!(),
        };
        let name = self.graph.names.intern(
            file.source
                .spelling(item.name.ok_or(Missing("macro item name"))?),
        );
        let id = if let Some(&id) = self.definitions.get(&site) {
            id
        } else {
            let (kind, rules) = self.macro_definition(site, name, form, capture)?;
            let attrs = self.expansion.macro_attributes(site).unwrap_or_default();
            let context = self
                .expansion
                .physical(Location {
                    file: site.file,
                    offset: span.start,
                })
                .1;
            let id = MacroId::try_from(self.expansion.records.len())?;
            self.expansion.records.push(MacroRecord {
                name,
                module,
                context,
                introduction,
                kind,
            });
            self.rules.push(rules);
            self.definitions.insert(site, id);
            if introduction != 0 {
                self.generated_names.insert(name);
            }
            if attrs.exported {
                self.paths.export(name, id, &mut self.ready);
            }
            if !matches!(form, macros::RuleForm::Legacy) {
                self.expansion.macro_definitions.entry(site).or_default();
            }
            id
        };
        Ok((name, id))
    }

    fn invoke(&mut self, task: Task) -> ExpandResult<()> {
        let file = self.graph.modules.file(task.site.file);
        let Syntax::Macro(path, _) = file.arena.node(task.site.node).kind else {
            return Ok(());
        };
        if path != task.path {
            return Ok(());
        }
        let span = file.span(path);
        let mut names = Vec::new();
        let absolute = super::resolve::append_path(file, path, &mut names);
        let location = Location {
            file: task.site.file,
            offset: span.start,
        };
        let syntax_context = self.expansion.context_at(location);
        let item_context = if self.graph.has_source_sysroot() {
            self.expansion.item_context(syntax_context)
        } else {
            0
        };
        let imported = if absolute {
            None
        } else {
            self.opaque_imported_macro(item_context, &names)
        };
        let opaque_import = imported.is_some();
        if let Some(resolved) = imported
            && (!matches!(resolved, paths::Resolved::Unresolved) || names.len() > 1)
        {
            return self.path_result(task, resolved);
        }
        let definition = self
            .expansion
            .context_record(item_context)
            .filter(|record| matches!(record.kind, MacroKind::Declarative { .. }));
        let lookup_module = definition.map_or(task.module, |record| record.module);
        // Before 2018 `::name!` selects a macro of the crate root's path
        // scope. Later the head of an absolute path is a crate.
        let legacy = absolute && self.graph.edition() == crate::edition::Edition::E2015;
        let (&[name], false) = (names.as_slice(), legacy) else {
            return self.qualified_macro_in(task, lookup_module, &names, absolute);
        };
        if absolute {
            return Err(self.unresolved(task));
        }
        if let Some(call) = syntax_context
            .checked_sub(1)
            .and_then(|index| self.expansion.calls.get(index as usize))
        {
            match self.expansion.records[call.selected as usize].kind {
                MacroKind::Declarative {
                    local_inner: true, ..
                } => return self.path_result(task, self.paths.name(ROOT, name)),
                MacroKind::Imported(index) => {
                    let definition = self.expansion.imported_definitions[index as usize];
                    if definition.attributes.local_inner {
                        return self.qualified_macro(task, &[definition.root, name], false);
                    }
                }
                _ => {}
            }
        }
        if !opaque_import && let Some(selected) = self.scope.get(name) {
            return self.one_unqualified(task, name, selected);
        }
        let selected = if opaque_import {
            paths::Resolved::Unresolved
        } else {
            self.scoped_macro(lookup_module, task.lexical, name)
        };
        match selected {
            paths::Resolved::Macro(selected) => return self.one_unqualified(task, name, selected),
            paths::Resolved::Ambiguous(_) => return self.path_result(task, selected),
            _ => {}
        }
        if let Some(builtin) = Builtin::from_name(self.graph.names.get(name))
            && builtin != Builtin::ConcatBytes
            && (builtin != Builtin::OptionEnv || !self.graph.modules.get(lookup_module).no_prelude)
        {
            let selected = self.builtin_id(name, builtin);
            return self.one_unqualified(task, name, selected);
        }
        if let paths::Resolved::Pending(key) = selected {
            let textual = self
                .scope
                .reachable_scopes()
                .map(|scope| paths::Key::Textual(scope, name));
            let local = self
                .scope
                .local_scopes()
                .map(|scope| paths::Key::Local(scope, name));
            let prelude = self
                .uses_source_prelude(lookup_module)
                .then_some(paths::Key::Prelude(name));
            self.paths.delay(
                task,
                textual
                    .chain(local)
                    .chain(std::iter::once(key))
                    .chain(prelude),
            );
            return Ok(());
        }
        self.path_result(task, selected)
    }

    fn builtin_id(&mut self, name: NameId, builtin: Builtin) -> MacroId {
        *self.builtin_ids[builtin as usize].get_or_insert_with(|| {
            let id = crate::arena_index::offset(self.expansion.records.len());
            self.expansion.records.push(MacroRecord {
                name,
                module: ROOT,
                context: 0,
                introduction: 0,
                kind: MacroKind::Builtin(builtin),
            });
            self.rules.push(None);
            id
        })
    }

    fn unresolved(&self, task: Task) -> ExpansionError {
        let offset = self
            .graph
            .modules
            .file(task.site.file)
            .span(task.site.node)
            .start;
        self.error(
            task.site.file,
            offset,
            "unresolved macro is not in textual scope or path scope",
            task.waiting.map(|_| task.parent),
        )
    }

    fn one_unqualified(&mut self, task: Task, name: NameId, selected: MacroId) -> ExpandResult<()> {
        self.unqualified_calls.push(UnqualifiedCall {
            context: self.expansion.next_context()?,
            lexical: task.lexical,
            name,
        });
        self.one(task, selected)
    }

    fn one(&mut self, task: Task, selected: MacroId) -> ExpandResult<()> {
        let file = self.graph.modules.file(task.site.file);
        let call = file.arena.node(task.site.node);
        let Syntax::Macro(path, capture) = call.kind else {
            return Ok(());
        };
        let original = call.span;
        if selected == test_attributes::BUILTIN_TEST {
            return Err(self.error(
                task.site.file,
                original.start,
                "test attribute requires attribute syntax",
                Some(task.parent),
            ));
        }
        if task.depth >= self.recursion_limit {
            return Err(self.error(
                task.site.file,
                original.start,
                format!("macro expansion recursion exceeds {}", self.recursion_limit),
                Some(task.parent),
            ));
        }
        let parent = if let Some(origin) = self.expansion.origin(Location {
            file: task.site.file,
            offset: original.start,
        }) && origin.context.is_none()
            && self
                .graph
                .modules
                .file(origin.file)
                .expansion
                .as_ref()
                .ok_or(Missing("macro origin expansion"))?
                .template
                .is_none()
        {
            self.expansion
                .physical(Location {
                    file: task.site.file,
                    offset: original.start,
                })
                .1
        } else {
            task.parent
        };
        let context = self.expansion.next_context()?;
        self.expansion.calls.push(Invocation {
            parent,
            selected,
            site: task.site,
            original,
            generated: original,
            rule: None,
            parser_calls: 0,
        });
        let marks = OutputMarks::new(file);
        if let Some(action) = self
            .expansion
            .source_builtin(selected)
            .and_then(source_builtins::SourceBuiltin::eager)
        {
            if let MacroKind::Imported(index) = self.expansion.records[selected as usize].kind
                && !self.imported_builtin_authorized(index)
            {
                return Err(self.error(
                    task.site.file,
                    original.start,
                    "builtin macro must come from the selected source provider",
                    Some(context),
                ));
            }
            return self.begin_eager(task, context, path, capture, action);
        }
        if let Some(builtin) = self.expansion.standard_builtin(selected) {
            if let MacroKind::Imported(index) = self.expansion.records[selected as usize].kind
                && !self.imported_builtin_authorized(index)
            {
                return Err(self.error(
                    task.site.file,
                    original.start,
                    "builtin macro must come from the selected source provider",
                    Some(context),
                ));
            }
            if builtin.eager() {
                return self.begin_eager(
                    task,
                    context,
                    path,
                    capture,
                    builtins::EagerAction::Value(builtin),
                );
            }
            let (root, events) = self.builtin(task, context, capture, builtin)?;
            return self.install_output(task, context, path, root, events, &marks);
        }
        let (root, events) = match self.expansion.records[selected as usize].kind {
            MacroKind::Builtin(_) => unreachable!(),
            MacroKind::SourceBuiltin { builtin, .. } => {
                self.source_builtin(task, context, capture, builtin)?
            }
            MacroKind::Declarative { .. } => self.declarative(task, context, capture, selected)?,
            MacroKind::Procedural(entry) => {
                self.expand_procedural(task, context, capture, entry)?
            }
            MacroKind::Imported(index) => {
                self.expand_imported(task, context, capture, selected, index)?
            }
        };
        self.install_output(task, context, path, root, events, &marks)
    }

    fn install_output(
        &mut self,
        task: Task,
        context: Context,
        path: NodeId,
        root: NodeId,
        events: Vec<MacroEvent>,
        marks: &OutputMarks,
    ) -> ExpandResult<()> {
        if task.literal_metadata {
            self.require_metadata(task.site.file, root, Some(context))?;
        }
        let file = &mut self.graph.modules.files[task.site.file.index()];
        let expansion = &*self.expansion;
        file.intern_appended(
            &mut self.graph.names,
            |span| {
                expansion
                    .origin(Location {
                        file: task.site.file,
                        offset: span.start,
                    })
                    .is_some_and(|origin| origin.context.is_none() && origin.include.is_none())
            },
            |span| expansion.imported_root(task.site.file, span),
        );
        self.index_expanded_test_attributes(task, root, marks.body_attributes);
        self.index_harness_tests(task.site.file, marks.body_attributes);
        self.index_attributes(task.site.file, marks.name_attributes)?;
        if task.grammar == MacroSite::Statements {
            self.statement_outputs.push(task.site);
        }
        let file = &mut self.graph.modules.files[task.site.file.index()];
        let invocation = task.site.node;
        file.replace(invocation, root, path)?;
        let len = file.arena.len();
        let configuration = &mut file.configuration;
        if !configuration.is_active(root) {
            configuration.disable(len, invocation, invocation);
        }
        if matches!(file.arena.node(root).kind, Syntax::Attributed(..)) {
            // The generated root is retained as provenance. Its owner facts
            // follow the copy that the surrounding syntax actually references.
            let owners = configuration.owners[marks.owners..]
                .iter_mut()
                .map(|owner| &mut owner.node);
            let names = configuration.name_attributes[marks.name_attributes..]
                .iter_mut()
                .map(|(owner, _)| owner);
            let bodies = configuration.body_attributes[marks.body_attributes..]
                .iter_mut()
                .map(|(owner, _)| owner);
            for owner in owners.chain(names).chain(bodies) {
                if *owner == root {
                    *owner = invocation;
                }
            }
        }
        configuration.disable(len, root, root);
        let path_span = file.span(path);
        let mut first = path;
        while first.index() > 0 {
            let previous = NodeId::new(first.index() - 1);
            let prev_span = file.span(previous);
            if prev_span.start < path_span.start || prev_span.end > path_span.end {
                break;
            }
            first = previous;
        }
        file.configuration.disable(file.arena.len(), first, path);
        let mut added_dependencies = 0;
        let selected = self.expansion.calls[context as usize - 1].selected;
        let is_include = self.expansion.standard_builtin(selected) == Some(Builtin::Include);
        let events = events.into_iter().rev().map(|event| {
            let event = match event {
                MacroEvent::Invocation(node, grammar) if node == root => {
                    MacroEvent::Invocation(task.site.node, grammar)
                }
                event => event,
            };
            if let MacroEvent::Invocation(node, _) = event
                && file.configuration.is_active(node)
            {
                added_dependencies += 1;
            }
            Event {
                file: task.site.file,
                context,
                depth: task.depth + 1,
                action: event,
                waiting: task.waiting,
                literal_metadata: task.literal_metadata,
            }
        });
        if is_include && task.waiting.is_none() {
            let events: Vec<_> = events.collect();
            if !events.is_empty() {
                self.ready.push_back(Work::Batch(task, events));
            }
        } else {
            self.work.extend(events.map(Work::Event));
        }
        if let Some(waiting) = task.waiting {
            let waiting = waiting.get();
            let eager = self
                .eager
                .get_mut(&waiting)
                .ok_or(Missing("pending eager invocation"))?;
            if marks.first_node < file.arena.len() {
                eager.retire.push((
                    NodeId::new(marks.first_node),
                    NodeId::new(file.arena.len() - 1),
                ));
            }
            eager.pending += added_dependencies;
            eager.pending -= 1;
            if eager.pending == 0 {
                self.work.push(Work::Resume(waiting));
            }
        }
        Ok(())
    }

    fn declarative_rules(
        rules: &[Option<Box<MacroDefinition>>],
        selected: MacroId,
    ) -> ExpandResult<&MacroDefinition> {
        rules
            .get(selected as usize)
            .and_then(Option::as_deref)
            .ok_or_else(|| Missing("selected declarative macro rules").into())
    }

    fn declarative(
        &mut self,
        task: Task,
        context: Context,
        capture: u32,
        selected: MacroId,
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        let file_id = task.site.file;
        let file = self.graph.modules.file(file_id);
        let range = file.arena.captures[capture as usize].clone();
        let input = MacroInput::collect(&file.source, &file.arena.forest, range)
            .map_err(|error| self.diagnostic(file_id, error, Some(context)))?;
        let definition_file = match self.expansion.records[selected as usize].kind {
            MacroKind::Declarative { site, .. } => site.file,
            MacroKind::Imported(index) => self.expansion.imported_definitions[index as usize]
                .file
                .ok_or(Missing("imported macro source file"))?,
            _ => unreachable!(),
        };
        let rules = Self::declarative_rules(&self.rules, selected)?;
        let matched = macros::match_rules(
            &file.source,
            &self.graph.modules.file(definition_file).source,
            rules,
            &input,
            &mut self.graph.names,
            &mut self.matcher,
            Some(&self.opaque),
        )
        .map_err(|error| self.matcher_diagnostic(file_id, error, context, selected))?;
        let definition = &self.graph.modules.file(definition_file).source;
        let output = macros::transcribe(
            rules,
            &matched,
            (definition, &file.source, &input),
            file.span(task.site.node).start,
        )
        .map_err(|error| self.diagnostic(file_id, error, Some(context)))?;
        self.tokens.clear();
        let start = self.append(file_id, "\n", context)?.end;
        let initial_captures = self.opaque.len();
        let mut captures = HashMap::default();
        let mut generated = output.generated.into_iter();
        for piece in output.pieces {
            let marker = match piece {
                Piece::Opaque(_, marker) | Piece::Lifetime(_, marker) => Some(marker),
                _ => None,
            };
            let (token, token_file, syntax_context, copied) = match piece {
                Piece::Definition(token) => (
                    Lexed {
                        token: Token {
                            kind: token.kind,
                            span: token.span,
                        },
                        suffix_start: Self::declarative_rules(&self.rules, selected)?
                            .suffix_start(token),
                    },
                    definition_file,
                    (token.kind != TokenKind::OpaqueFragment).then_some(context),
                    None,
                ),
                Piece::Invocation(_) | Piece::Lifetime(..) => {
                    let pos = piece.invocation_position();
                    let token = input.token(pos).ok_or(Missing("macro invocation token"))?;
                    let copied = if token.is_generated() {
                        self.spelling.clear();
                        let spelling = input.token_spelling(
                            &self.graph.modules.file(file_id).source,
                            pos,
                            &mut self.spelling,
                        )?;
                        Some(spelling.to_owned())
                    } else {
                        None
                    };
                    (token.lexed(pos.byte), file_id, None, copied)
                }
                Piece::Crate(span) => (
                    Lexed {
                        token: Token {
                            kind: TokenKind::CrateRoot,
                            span,
                        },
                        suffix_start: span.end,
                    },
                    definition_file,
                    Some(context),
                    Some("$crate".to_owned()),
                ),
                Piece::Opaque(id, _) => {
                    let (token, copied) = self.declarative_capture(
                        file_id,
                        context,
                        &input,
                        &matched,
                        id,
                        &mut captures,
                    )?;
                    (token, file_id, None, copied)
                }
                Piece::Doc(id) => {
                    let doc = Self::declarative_rules(&self.rules, selected)?.document(id);
                    let span = doc.origin;
                    let source = &self.graph.modules.file(definition_file).source;
                    let kind = if source.spelling(span).starts_with("//!") {
                        TokenKind::InnerLineDoc
                    } else if source.spelling(span).starts_with("///") {
                        TokenKind::OuterLineDoc
                    } else if doc.style == crate::token_tree::Style::Inner {
                        TokenKind::InnerBlockDoc
                    } else {
                        TokenKind::OuterBlockDoc
                    };
                    (
                        Lexed {
                            token: Token { span, kind },
                            suffix_start: span.end,
                        },
                        definition_file,
                        Some(context),
                        None,
                    )
                }
                Piece::Integer(expression, value) => {
                    let span = Self::declarative_rules(&self.rules, selected)?
                        .metavar_span(expression)
                        .ok_or(Missing("metavariable expression span"))?;
                    (
                        Lexed {
                            token: Token {
                                kind: TokenKind::Integer,
                                span,
                            },
                            suffix_start: span.end,
                        },
                        definition_file,
                        Some(context),
                        Some(value.to_string()),
                    )
                }
                Piece::Generated(_) => {
                    let generated = generated
                        .next()
                        .ok_or(Missing("generated macro identifier"))?;
                    let span = generated.origin;
                    (
                        Lexed {
                            token: Token {
                                kind: TokenKind::Identifier,
                                span,
                            },
                            suffix_start: span.end,
                        },
                        definition_file,
                        Some(context),
                        Some(generated.text),
                    )
                }
            };
            let published = self.publish_declarative_token(
                file_id,
                token_file,
                token,
                context,
                syntax_context,
                copied,
            )?;
            if let Some(marker) = marker {
                self.record_procedural_capture(
                    file_id,
                    published.start,
                    definition_file,
                    selected,
                    marker,
                )?;
            }
        }
        let end = self.graph.modules.file(file_id).source.len();
        let span = Span { start, end };
        let call = &mut self.expansion.calls[context as usize - 1];
        call.generated = span;
        call.rule = NonZeroU32::new(u32::try_from(matched.rule + 1)?);
        call.parser_calls = matched.parser_calls;
        if self.opaque.len() != initial_captures {
            self.opaque.retain(file_id, matched, input);
            self.expansion.captures = self.opaque.len();
        }
        self.parse_output(task, context, span)
    }

    fn publish_declarative_token(
        &mut self,
        file_id: FileId,
        token_file: FileId,
        mut token: Lexed,
        context: Context,
        syntax_context: Option<Context>,
        copied: Option<String>,
    ) -> ExpandResult<Span> {
        let original = token.token.span;
        let span = if let Some(text) = copied {
            self.append(file_id, &text, context)?
        } else {
            self.copy(file_id, token_file, original, context)?
        };
        token.token.span = span;
        if token.token.kind != TokenKind::OpaqueFragment {
            token.suffix_start =
                span.start + (token.suffix_start - original.start).min(span.end - span.start);
        }
        if self.expansion.foreign_editions {
            let spelling = self.graph.modules.file(file_id).source.spelling(span);
            let keyword = match token.token.kind {
                TokenKind::Identifier => spelling,
                TokenKind::RawIdentifier => spelling.strip_prefix("r#").unwrap_or(spelling),
                TokenKind::Lifetime => &spelling[1..],
                _ => "",
            };
            if crate::identifier::edition_keyword(keyword).is_some() || spelling == "..." {
                let edition = self
                    .graph
                    .modules
                    .file(token_file)
                    .source
                    .token_edition(original.start);
                self.graph.modules.files[file_id.index()]
                    .source
                    .record_token_edition(span, edition);
            }
        }
        let unit = &self.graph.modules.files[file_id.index()];
        if matches!(
            token.token.kind,
            TokenKind::Identifier | TokenKind::RawIdentifier
        ) && !matches!(unit.source.spelling(span), "true" | "false" | "$crate")
        {
            self.graph.names.intern(unit.source.spelling(span));
        }
        self.tokens.push(token);
        self.expansion.origins[file_id.index()].push(Origin {
            span,
            file: token_file,
            source: original,
            context: syntax_context.and_then(NonZeroU32::new),
            include: None,
        });
        self.append(file_id, " ", context)?;
        Ok(span)
    }

    fn parse_output(
        &mut self,
        task: Task,
        context: Context,
        span: Span,
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        let file_id = task.site.file;
        let atomic = self.crate_atomic();
        let trailing_semi = (task.grammar == MacroSite::Expression)
            .then(|| {
                let last = self.tokens.last()?;
                let file = self.graph.modules.file(file_id);
                (last.token.kind == TokenKind::Punctuation
                    && file.source.spelling(last.token.span) == ";")
                    .then_some(last.token.span.start)
            })
            .flatten();
        let external_semi = trailing_semi.is_some_and(|semi| {
            let selected = self.expansion.calls[context as usize - 1].selected;
            matches!(
                self.expansion.records[selected as usize].kind,
                MacroKind::Imported(_) | MacroKind::Procedural(_)
            ) || self.expansion.token_from_external_macro(file_id, semi)
        });
        let allow_semi = trailing_semi.is_some()
            && (external_semi
                || self.options.body_attributes()
                || self.graph.source_options.cap_lints
                || self.graph.source_options.lint_cap
                    == Some(crate::syntax::configuration::Level::Warn));
        let grammar = if allow_semi {
            MacroSite::ExpressionAllowSemi
        } else {
            task.grammar
        };
        let expansion = &*self.expansion;
        let allowance = |offset| expansion.allows_atomic_at(file_id, offset);
        let file = &mut self.graph.modules.files[file_id.index()];
        let mut tokens = self.tokens.iter().copied();
        let (root, events) = parser::parse_expansion(
            &file.source,
            &mut tokens,
            grammar,
            span,
            &mut file.arena,
            &mut self.parser,
            (
                self.options,
                &mut file.configuration,
                &self.opaque,
                crate::cfg::ExpansionFacts {
                    atomic,
                    allowance: Some(&allowance),
                    captured: Some(&self.opaque),
                },
            ),
        )
        .map_err(|mut error| {
            if error.message == crate::cfg::ATOMIC_GATE {
                return ExpansionError::from(Error::syntax(file_id, error));
            }
            if error.message == "suffix on non-numeric literal"
                || error.offset >= span.end
                || self
                    .expansion
                    .origin(Location {
                        file: file_id,
                        offset: error.offset,
                    })
                    .is_none()
            {
                error.offset = self.expansion.calls[context as usize - 1].original.start;
            }
            self.diagnostic(file_id, error, Some(context))
        })?;
        if let Some(items) = &mut self.proc_items {
            items.retain_tokens(file_id, span, &self.tokens, &events);
        }
        if let Some(semi) = trailing_semi
            && allow_semi
            && !external_semi
            && self.options.body_attributes()
            && self
                .graph
                .modules
                .file(file_id)
                .configuration
                .is_active(root)
        {
            self.expansion
                .expression_macro_semicolons
                .push((file_id, semi));
        }
        Ok((root, events))
    }

    fn crate_atomic(&self) -> bool {
        self.graph.modules.files[0].configuration.atomic_feature
    }

    fn append(&mut self, file: FileId, spelling: &str, context: Context) -> ExpandResult<Span> {
        self.graph.modules.files[file.index()]
            .source
            .append(spelling)
            .map_err(|error| self.diagnostic(file, error, Some(context)))
    }

    fn copy(
        &mut self,
        file: FileId,
        origin: FileId,
        span: Span,
        context: Context,
    ) -> ExpandResult<Span> {
        let units = &mut self.graph.modules.files;
        let result = if file == origin {
            units[file.index()].source.copy_span(span)
        } else if file.index() < origin.index() {
            let (left, right) = units.split_at_mut(origin.index());
            left[file.index()]
                .source
                .append(right[0].source.spelling(span))
        } else {
            let (left, right) = units.split_at_mut(file.index());
            right[0]
                .source
                .append(left[origin.index()].source.spelling(span))
        };
        result.map_err(|error| self.diagnostic(file, error, Some(context)))
    }

    fn diagnostic(
        &self,
        file: FileId,
        error: Diagnostic,
        context: Option<Context>,
    ) -> ExpansionError {
        self.expansion
            .diagnostic(self.graph, Error::syntax(file, error), context)
    }

    fn error(
        &self,
        file: FileId,
        offset: Offset,
        message: impl Into<String>,
        context: Option<Context>,
    ) -> ExpansionError {
        self.expansion
            .diagnostic(self.graph, Error::new(file, offset, message), context)
    }
}
