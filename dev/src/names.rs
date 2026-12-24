mod analysis;
pub use analysis::{Analysis, analyze};
mod api_policy;
mod collect;
mod definitions;
mod expansion;
mod external;
mod imports;
mod load;
mod metadata;
mod native_symbol;
mod pattern;
mod resolution_listing;
mod resolve;
mod resumable;
mod source_bindings;
pub(crate) use source_bindings::{
    AllocatorSelection, Arithmetic, InlineCalls, LintProfile, ReleaseChannel, SourceContractLimits,
    SourceOptions, Sysroot,
};
mod types;
pub(crate) use metadata::CrateIdentity;

use crate::fasthash::HashMap;

use std::fmt;
use std::hash::BuildHasher;

use crate::arena_index::ArenaIndex;
use std::num::NonZeroU32;

use crate::cfg::Options;
use crate::source::{Diagnostic, Missing, Offset, SourceError};
use crate::syntax::{NodeId, Syntax};

use crate::interner::{NameId, Names};
pub(crate) use expansion::{ExpansionError, expand};
use load::Modules;
pub(crate) use load::{Environment, ExpansionProvider, Input, SourceProvider};
pub(crate) use metadata::{
    MetadataInputs, MetadataLoadError, MetadataOutput, MetadataSource, SourceArtifacts,
};
pub use types::WarningCode;
pub(crate) use types::{
    LibraryIdentity, NativeLinks, ObjectWriter, Program, SemanticView, TargetIntrinsicCensus,
    UnitWriter, Warning, x86_target_features,
};

macro_rules! ids {
    ($($id:ident),+ $(,)?) => {$(
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        struct $id(NonZeroU32);

        impl $id {
            fn new(index: usize) -> Self {
                Self(crate::arena_index::slot(index))
            }

            fn ordinal(self) -> u32 {
                self.0.get()-1
            }

            fn index(self) -> usize {
                self.ordinal() as usize
            }
        }

        impl fmt::Display for $id {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.index().fmt(f)
            }
        }
    )+};
}

ids!(FileId, ModuleId, ScopeId, DefId, ImportId, SlotId);
const ROOT: ModuleId = ModuleId(NonZeroU32::MIN);
const ROOT_SCOPE: ScopeId = ScopeId(NonZeroU32::MIN);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
struct Site {
    file: FileId,
    node: NodeId,
}

#[derive(Debug)]
pub(crate) struct Error {
    file: FileId,
    offset: Offset,
    message: String,
    subject: ErrorSubject,
    expanded_location: bool,
    // Course views keep the original file number and offset, including
    // those within imported rules. The driver reports a physical file.
    reported: Option<Box<ReportedSource>>,
}

#[derive(Debug)]
struct ReportedSource {
    file: FileId,
    offset: Offset,
    path: std::path::PathBuf,
}

/// Where a source diagnostic points: its file's index in the crate, the
/// byte offset in that file and, when known, the path the crate opened it by.
#[derive(Clone, Copy)]
pub(crate) struct SourcePosition<'a> {
    pub(crate) file: usize,
    pub(crate) offset: Offset,
    pub(crate) path: Option<&'a std::path::Path>,
}

#[derive(Debug)]
enum ErrorSubject {
    Source,
    Layout(u32),
    Invariant,
    /// An invariant failure observed while checking a known source position.
    LocatedInvariant,
}

impl From<Missing> for Error {
    #[cold]
    fn from(Missing(fact): Missing) -> Self {
        Self::internal(format!("missing {fact}"))
    }
}

impl Error {
    #[cold]
    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self {
            subject: ErrorSubject::Invariant,
            ..Self::new(FileId(NonZeroU32::MIN), 0, message)
        }
    }

    /// Report a missing fact together with the source position whose
    /// checking required it, so the failure names its trigger.
    #[cold]
    fn internal_at(file: FileId, offset: Offset, message: impl Into<String>) -> Self {
        Self {
            subject: ErrorSubject::LocatedInvariant,
            ..Self::new(file, offset, message)
        }
    }

    fn new(file: FileId, offset: Offset, message: impl Into<String>) -> Self {
        Self {
            file,
            offset,
            message: message.into(),
            subject: ErrorSubject::Source,
            expanded_location: false,
            reported: None,
        }
    }

    fn with_path(mut self, path: &std::path::Path) -> Self {
        self.reported = Some(Box::new(ReportedSource {
            file: self.file,
            offset: self.offset,
            path: path.to_owned(),
        }));
        self
    }

    /// The source position of a diagnostic about the crate's source; none
    /// for an internal or layout error.
    pub(crate) fn source_position(&self) -> Option<SourcePosition<'_>> {
        matches!(self.subject, ErrorSubject::Source).then(|| {
            let named = self.reported.as_deref();
            SourcePosition {
                file: named.map_or(self.file, |p| p.file).index(),
                offset: named.map_or(self.offset, |p| p.offset),
                path: named.map(|p| p.path.as_path()),
            }
        })
    }

    /// The diagnostic's message, without its position.
    pub(crate) fn message(&self) -> &str {
        &self.message
    }

    fn at_expanded_location(mut self) -> Self {
        self.expanded_location = true;
        self
    }

    fn layout(ty: u32, message: &'static str) -> Self {
        Self {
            subject: ErrorSubject::Layout(ty),
            ..Self::new(FileId::new(0), 0, message)
        }
    }

    pub(crate) fn is_internal(&self) -> bool {
        matches!(
            self.subject,
            ErrorSubject::Invariant | ErrorSubject::LocatedInvariant
        )
    }

    fn source(file: FileId, error: SourceError) -> Self {
        let offset = match error {
            SourceError::InvalidUtf8(offset) => Offset::try_from(offset).unwrap_or(Offset::MAX),
            SourceError::TooLong => 0,
        };
        Self::new(file, offset, error.to_string())
    }

    pub(crate) fn root_source(error: SourceError) -> Self {
        Self::source(FileId::new(0), error)
    }

    fn syntax(file: FileId, error: Diagnostic) -> Self {
        Self::new(file, error.offset, error.message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.subject {
            ErrorSubject::Invariant => write!(f, "internal compiler error: {}", self.message),
            ErrorSubject::LocatedInvariant => write!(
                f,
                "internal compiler error: file {}: {}: {}",
                self.file, self.offset, self.message
            ),
            ErrorSubject::Layout(ty) => write!(f, "type {ty}: {}", self.message),
            ErrorSubject::Source => {
                write!(f, "file {}: {}: {}", self.file, self.offset, self.message)
            }
        }
    }
}

type Result<T = ()> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[repr(u8)]
enum Namespace {
    Type,
    Value,
    Macro,
    Lifetime,
    Label,
}

impl Namespace {
    const ITEMS: [Self; 3] = [Self::Type, Self::Value, Self::Macro];

    fn label(self) -> &'static str {
        match self {
            Self::Type => "type",
            Self::Value => "value",
            Self::Macro => "macro",
            Self::Lifetime => "lifetime",
            Self::Label => "label",
        }
    }
}

macro_rules! kinds {
    ($($kind:ident => $label:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        #[repr(u8)]
        enum Kind { $($kind),+ }

        impl Kind {
            fn label(self) -> &'static str {
                match self { $(Self::$kind => $label),+ }
            }
        }
    };
}

kinds! {
    Primitive => "primitive", Module => "module", Function => "function",
    Struct => "struct", Constructor => "constructor", Enum => "enum",
    Variant => "variant", Trait => "trait", BuiltinTrait => "builtin-trait",
    TraitAlias => "trait-alias",
    Alias => "alias", Const => "const", Static => "static", Generic => "generic",
    Local => "local", Parameter => "parameter", SelfType => "self-type",
    Macro => "macro", BuiltinMacro => "builtin-macro", ExternCrate => "extern-crate", ForeignType => "foreign-type",
    Label => "label", Lifetime => "lifetime",
    AsyncBlock => "async-block", GeneratorBlock => "generator-block",
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Access(Option<ModuleId>);

impl Access {
    const PUBLIC: Self = Self(None);
    const LIBRARY_PRIVATE: Self = Self(Some(ModuleId(NonZeroU32::MAX)));

    fn local(module: ModuleId) -> Self {
        Self(Some(module))
    }
}

impl fmt::Display for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(module) => write!(f, "module:{module}"),
            None => f.write_str("public"),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct ScopeFlags(u16);

impl ScopeFlags {
    const BARRIER: Self = Self(1);
    const ASSOCIATED: Self = Self(2);
    const VARIANTS: Self = Self(4);
    const CLOSURE: Self = Self(8);
    const EXPANSION: Self = Self(16);
    const INHERIT_GENERICS: Self = Self(32);
    const EXTERN: Self = Self(64);
    const QUANTIFIED: Self = Self(128);
    const FOREIGN_NON_EXHAUSTIVE_VARIANT: Self = Self(256);
    const TRAIT_BODY: Self = Self(512);
    const METADATA_MODULE: Self = Self(1024);

    fn quantified(present: bool) -> Self {
        if present {
            Self::QUANTIFIED
        } else {
            Self::default()
        }
    }

    fn has(self, flag: Self) -> bool {
        self.0 & flag.0 != 0
    }

    fn with(self, flag: Self) -> Self {
        Self(self.0 | flag.0)
    }
}

struct Scope {
    module: ModuleId,
    parent: Option<ScopeId>,
    first: Option<SlotId>,
    last: Option<SlotId>,
    nominal_self: Option<DefId>,
    flags: ScopeFlags,
}

#[derive(Clone, Copy)]
struct Definition {
    name: NameId,
    scope: ScopeId,
    access: Access,
    site: Option<Site>,
    members: Option<ScopeId>,
    namespace: Namespace,
    kind: Kind,
}

impl Definition {
    fn source_site(&self) -> std::result::Result<Site, Missing> {
        self.site
            .ok_or(Missing("source site of a local definition"))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Origin {
    Direct,
    Import(ImportId),
    Glob(ImportId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Binding {
    def: DefId,
    access: Access,
    origin: Origin,
    ambiguous: bool,
}

impl Binding {
    fn direct(def: DefId, access: Access) -> Self {
        Self {
            def,
            access,
            origin: Origin::Direct,
            ambiguous: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Key {
    scope: ScopeId,
    name: NameId,
    namespace: Namespace,
    context: u32,
}

struct Slot {
    key: Key,
    binding: Option<Binding>,
    next: Option<SlotId>,
}

#[derive(Clone, Copy, Debug)]
enum Target {
    Def(DefId),
    Associated(DefId),
    SelfConstructor(DefId),
    PendingExpansion(ScopeId),
}

struct Reference {
    site: Site,
    scope: ScopeId,
    target: Target,
    namespace: Namespace,
}

struct Expansion {
    site: Site,
    scope: ScopeId,
}

#[derive(Clone, Copy)]
struct PointerAdd {
    owner: DefId,
    method: DefId,
    element: DefId,
}

#[derive(Clone, Copy)]
struct SliceLength {
    ordinal: usize,
    owner: DefId,
    method: DefId,
    element: DefId,
    source: Site,
}

// Resolution keeps the function's signature scope until typing assigns the
// synthetic input binders their definition IDs.
#[derive(Default)]
enum AnonymousTypeInputs {
    #[default]
    None,
    Unreserved(Box<[(DefId, ScopeId, Site)]>),
    Reserved(Box<[(DefId, DefId)]>),
}

type FeatureNames = HashMap<DefId, Box<[Box<str>]>>;

#[derive(Default)]
struct SyntaxFeatures {
    impl_traits: bool,
    async_signatures: bool,
    trait_objects: bool,
}

pub(crate) struct Graph {
    names: Names,
    modules: Modules,
    scopes: Vec<Scope>,
    definitions: definitions::Definitions,
    primitive_base: Option<DefId>,
    aggregate_definitions: Vec<DefId>,
    language_drop: Option<DefId>,
    source_options: SourceOptions,
    source_crate_name: Option<Box<str>>,
    defining_scopes: Option<Box<HashMap<ScopeId, DefId>>>,
    opaque_defining_aliases: Option<Box<HashMap<Site, Box<[DefId]>>>>,
    requested_feature_spans: std::sync::OnceLock<Box<[crate::source::Span]>>,
    coroutine_closures: Option<Box<crate::fasthash::HashSet<Site>>>,
    api_policies: HashMap<DefId, api_policy::Policy>,
    feature_bounds: FeatureNames,
    imported_policies: metadata::policies::Imports,
    const_body_allowances: Option<Box<FeatureNames>>,
    incoherent_inherent_heads: Option<Box<crate::fasthash::HashSet<DefId>>>,
    foreign_inherent_members: Option<Box<[metadata::foreign_inherent::Entry]>>,
    incoherent_inherent_members: Option<Box<crate::fasthash::HashSet<Site>>>,
    may_dangle_parameters: Option<Box<crate::fasthash::HashSet<Site>>>,
    enabled_library_features: crate::fasthash::HashSet<Box<str>>,
    check_library_prefixes: bool,
    library_prefixes: Vec<(Site, DefId)>,
    source_roles: Option<Box<source_bindings::Roles>>,
    imported_prelude: Option<ScopeId>,
    source_range_uses: u8,
    source_slice_method_use: bool,
    source_slice_method_names: Option<Box<[NameId]>>,
    source_inherent_members: Option<Box<SourceInherentMembers>>,
    call_traits: Option<Box<external::CallTraits>>,
    auto_markers: Option<Box<[Option<DefId>; 5]>>,
    pointer_add: Option<[PointerAdd; 2]>,
    slice_length: Option<SliceLength>,
    external_option: Option<Box<(external::OptionHeader, Site)>>,
    external_result: Option<Box<(external::ResultHeader, Site)>>,
    iteration: Option<Box<(external::IterationHeader, Site)>>,
    slice_cursors: Option<Box<([external::SliceCursorHeader; 2], Site)>>,
    clone_hook: Option<Box<external::CloneHeader>>,
    range: Option<Box<(external::RangeHeader, Site)>>,
    manually_drop: Option<Box<(external::ManuallyDropHeader, Site)>>,
    comparison: Option<Box<external::ComparisonHeader>>,
    atomic_ordering: Option<Box<external::AtomicOrdering>>,
    memory: Option<Box<external::MemoryHeader>>,
    source_intrinsics: Vec<(DefId, source_bindings::SourceIntrinsic)>,
    intrinsic_headers: Vec<DefId>,
    atomic: Option<Box<external::AtomicHeader>>,
    assignments: Vec<external::AssignmentHeader>,
    operators: Vec<external::OperatorHeader>,
    index_operators: [Option<std::num::NonZeroUsize>; 2],
    slots: Vec<Slot>,
    bindings: ArenaIndex<SlotId>,
    binding_hash: crate::fasthash::Build,
    shadowed_items: HashMap<Key, Binding>,
    displaced_parameters: Option<Box<HashMap<Key, Binding>>>,
    metadata: Option<Box<MetadataInputs>>,
    legacy_metadata: Option<Box<metadata::LegacyArguments>>,
    extern_aliases: HashMap<NameId, DefId>,
    extern_targets: HashMap<DefId, DefId>,
    // Host identities of procedural macros, written when a library re-exports one.
    procedural_macros: Option<Box<HashMap<DefId, Box<str>>>>,
    imported_mutable_statics: crate::fasthash::HashSet<DefId>,
    extern_blocks: Vec<(ScopeId, Site)>,
    global_assembly: Box<[(DefId, Site)]>,
    foreign_types: Vec<DefId>,
    references: Vec<Reference>,
    method_scopes: HashMap<Site, ScopeId>,
    expression_modules: HashMap<Site, ModuleId>,
    type_level_const_queries: bool,
    syntax_features: SyntaxFeatures,
    anonymous_inputs: AnonymousTypeInputs,
    expansions: Vec<Expansion>,
    imports: Vec<imports::Import>,
    private_globs: Option<Box<HashMap<ScopeId, ImportId>>>,
    hidden_glob_reexports: Vec<(Site, Namespace)>,
    // Public unnamed trait re-exports that dependency metadata publishes in
    // its modules. A glob of such a module brings the trait into scope.
    imported_anonymous_types: Vec<(ScopeId, DefId)>,
    anonymous_types: std::sync::OnceLock<Box<[(ScopeId, DefId, Access)]>>,
    import_paths: Vec<NameId>,
    expansion: Option<expansion::Expanded>,
}

struct SourceInherentMembers {
    root: DefId,
    root_methods: Box<[NameId]>,
    root_used: bool,
    primitives: Box<[metadata::primitive_inherent::Entry]>,
}

/// The crate root's file after expansion, for a tool that reads the expanded
/// items themselves, as the procedural-macro interface does. An item macro
/// there has become an `Expansion` node that lists its items.
pub(crate) struct RootSyntax<'a> {
    pub(crate) source: &'a crate::source::Source,
    pub(crate) arena: &'a crate::syntax::Arena,
    pub(crate) configuration: &'a crate::syntax::configuration::Configuration,
    pub(crate) items: crate::syntax::Children,
}

impl Graph {
    pub(crate) fn root_syntax(&self) -> RootSyntax<'_> {
        let root = self.modules.get(ROOT);
        let file = self.modules.file(root.file);
        RootSyntax {
            source: &file.source,
            arena: &file.arena,
            configuration: &file.configuration,
            items: root.items,
        }
    }

    pub(crate) fn retain_source_async_drop_bodies(&mut self) {
        if self.syntax_features.async_signatures && self.requests_feature("async_drop") {
            self.source_options.bodies.generated = true;
        }
    }

    fn written_async_function(&self, def: DefId) -> bool {
        use crate::syntax::items::ItemKind;
        self.definitions
            .get(def.index())
            .and_then(|definition| definition.site)
            .is_some_and(|source| {
                matches!(self.item_kind_at(source), Some(ItemKind::Function { qualifiers, .. })
                if qualifiers.asynchronous)
            })
    }
    fn edition(&self) -> crate::edition::Edition {
        self.modules.files[0].source.edition()
    }

    fn source_inherent_root(&self) -> Option<DefId> {
        match &self.source_options.sysroot {
            Sysroot::Provider => self.modules.get(ROOT).definition,
            Sysroot::Client(_) => self
                .source_inherent_members
                .as_ref()
                .map(|members| members.root),
            Sysroot::Bootstrap => None,
        }
    }

    fn new(names: Names, modules: Modules) -> Self {
        Self {
            names,
            modules,
            scopes: Vec::new(),
            definitions: definitions::Definitions::default(),
            primitive_base: None,
            aggregate_definitions: Vec::new(),
            language_drop: None,
            source_options: SourceOptions::default(),
            source_crate_name: None,
            defining_scopes: None,
            opaque_defining_aliases: None,
            requested_feature_spans: std::sync::OnceLock::new(),
            coroutine_closures: None,
            api_policies: HashMap::default(),
            feature_bounds: HashMap::default(),
            imported_policies: metadata::policies::Imports::default(),
            const_body_allowances: None,
            incoherent_inherent_heads: None,
            foreign_inherent_members: None,
            incoherent_inherent_members: None,
            may_dangle_parameters: None,
            enabled_library_features: crate::fasthash::HashSet::default(),
            check_library_prefixes: false,
            library_prefixes: Vec::new(),
            source_roles: None,
            imported_prelude: None,
            source_range_uses: 0,
            source_slice_method_use: false,
            source_slice_method_names: None,
            source_inherent_members: None,
            call_traits: None,
            auto_markers: None,
            pointer_add: None,
            slice_length: None,
            external_option: None,
            external_result: None,
            iteration: None,
            slice_cursors: None,
            clone_hook: None,
            range: None,
            manually_drop: None,
            comparison: None,
            atomic_ordering: None,
            memory: None,
            source_intrinsics: Vec::new(),
            intrinsic_headers: Vec::new(),
            atomic: None,
            assignments: Vec::new(),
            operators: Vec::new(),
            index_operators: [None; 2],
            slots: Vec::new(),
            bindings: ArenaIndex::new(),
            binding_hash: crate::fasthash::Build,
            shadowed_items: HashMap::default(),
            displaced_parameters: None,
            metadata: None,
            legacy_metadata: None,
            extern_aliases: HashMap::default(),
            extern_targets: HashMap::default(),
            procedural_macros: None,
            imported_mutable_statics: crate::fasthash::HashSet::default(),
            extern_blocks: Vec::new(),
            global_assembly: Box::default(),
            foreign_types: Vec::new(),
            references: Vec::new(),
            method_scopes: HashMap::default(),
            expression_modules: HashMap::default(),
            type_level_const_queries: false,
            syntax_features: SyntaxFeatures::default(),
            anonymous_inputs: AnonymousTypeInputs::None,
            expansions: Vec::new(),
            imports: Vec::new(),
            private_globs: None,
            hidden_glob_reexports: Vec::new(),
            imported_anonymous_types: Vec::new(),
            anonymous_types: std::sync::OnceLock::new(),
            import_paths: Vec::new(),
            expansion: None,
        }
    }

    fn scope(&self, id: ScopeId) -> &Scope {
        &self.scopes[id.index()]
    }

    fn def(&self, id: DefId) -> Definition {
        self.definitions.at(id.index())
    }

    fn mutable_static(&self, id: DefId) -> bool {
        if self.imported_mutable_statics.contains(&id) {
            return true;
        }
        let definition = self.def(id);
        let Some(site) = definition.site.filter(|_| definition.kind == Kind::Static) else {
            return false;
        };
        let file = self.modules.file(site.file);
        let Syntax::Item(item, _) = file.arena.node(site.node).kind else {
            return false;
        };
        matches!(
            file.arena.items.records[item.0 as usize].kind,
            crate::syntax::items::ItemKind::Static { mutable: true, .. }
        )
    }

    fn new_scope(
        &mut self,
        module: ModuleId,
        parent: Option<ScopeId>,
        flags: ScopeFlags,
    ) -> ScopeId {
        let id = ScopeId::new(self.scopes.len());
        self.scopes.push(Scope {
            module,
            parent,
            flags,
            first: None,
            last: None,
            nominal_self: None,
        });
        id
    }

    fn new_def(&mut self, definition: Definition) -> DefId {
        let id = DefId::new(self.definitions.len());
        self.definitions.push(definition);
        id
    }

    fn slot(&self, key: Key, hash: u64) -> Option<SlotId> {
        self.bindings
            .find(hash, |id| self.slots[id.index()].key == key)
            .copied()
    }

    fn binding(&self, key: Key) -> Option<Binding> {
        self.stored_binding(key)
            .or_else(|| self.private_glob_binding(key))
    }

    fn stored_binding(&self, key: Key) -> Option<Binding> {
        self.slot(key, self.binding_hash.hash_one(key))
            .and_then(|id| self.slots[id.index()].binding)
    }

    fn displaced_parameter(&self, key: Key) -> Option<Binding> {
        self.displaced_parameters.as_ref()?.get(&key).copied()
    }

    fn source_prelude_scope(&self) -> Option<ScopeId> {
        if let Some((_, module)) = self
            .expansion
            .as_ref()
            .and_then(|expanded| expanded.source_prelude)
        {
            return self.modules.get(module?).scope;
        }
        self.imported_prelude
    }

    fn put_binding(&mut self, key: Key, binding: Option<Binding>) -> bool {
        self.replace_binding(key, binding) != binding
    }

    fn replace_binding(&mut self, key: Key, binding: Option<Binding>) -> Option<Binding> {
        let hash = self.binding_hash.hash_one(key);
        if let Some(id) = self.slot(key, hash) {
            let slot = &mut self.slots[id.index()];
            return std::mem::replace(&mut slot.binding, binding);
        }
        binding?;
        let id = SlotId::new(self.slots.len());
        let scope = &mut self.scopes[key.scope.index()];
        if let Some(last) = scope.last {
            self.slots[last.index()].next = Some(id);
        } else {
            scope.first = Some(id);
        }
        scope.last = Some(id);
        self.slots.push(Slot {
            key,
            binding,
            next: None,
        });
        let slots = &self.slots;
        let hasher = &self.binding_hash;
        self.bindings
            .insert_unique(hash, id, |id| hasher.hash_one(slots[id.index()].key));
        None
    }

    fn define(
        &mut self,
        definition: Definition,
        offset: Offset,
        bind: bool,
        shadow: bool,
    ) -> Result<DefId> {
        let Definition {
            scope,
            namespace,
            name,
            access,
            site,
            ..
        } = definition;
        // Extern declarations carry the block's identity, with ordinary
        // names visible in the block's surrounding item scope.
        let scope = if self.scope(scope).flags.has(ScopeFlags::EXTERN) {
            self.scope(scope)
                .parent
                .ok_or(Missing("scope enclosing extern block"))?
        } else {
            scope
        };
        let key = Key {
            context: if bind
                && definition.kind != Kind::SelfType
                && let Some(site) = site
            {
                self.item_binding_context(site)
            } else {
                0
            },
            scope,
            namespace,
            name,
        };
        if bind
            && self.expansion.is_some()
            && matches!(definition.kind, Kind::Local | Kind::Parameter | Kind::Label)
        {
            let def = self.new_def(definition);
            self.bind_hygienic(def, offset)?;
            return Ok(def);
        }
        if bind
            && !shadow
            && let Some(previous) = self.binding(key)
        {
            let previous_kind = self.def(previous.def).kind;
            let member = |kind| {
                kind == Kind::Variant
                    || self.scope(scope).flags.has(ScopeFlags::ASSOCIATED)
                        && matches!(kind, Kind::Alias | Kind::Const | Kind::Function)
            };
            // Members have qualified lookup. An identically named generic
            // is still visible to unqualified lookup in the same scope.
            if member(definition.kind) && previous_kind == Kind::Generic {
                self.displaced_parameters
                    .get_or_insert_with(Box::default)
                    .insert(key, previous);
            } else if definition.kind == Kind::Generic
                && member(previous_kind)
                && self.displaced_parameter(key).is_none()
            {
                let def = self.new_def(definition);
                let binding = Binding::direct(def, access);
                self.displaced_parameters
                    .get_or_insert_with(Box::default)
                    .insert(key, binding);
                return Ok(def);
            } else {
                return Err(Error::new(
                    definition.source_site()?.file,
                    offset,
                    if definition.kind == Kind::Generic
                        && namespace != Namespace::Lifetime
                        && self.expansion.is_some()
                    {
                        "duplicate generic parameter".into()
                    } else {
                        format!(
                            "duplicate {} name `{}`",
                            namespace.label(),
                            self.names.get(name)
                        )
                    },
                ));
            }
        }
        let def = self.new_def(definition);
        if bind {
            let previous = self.replace_binding(key, Some(Binding::direct(def, access)));
            if matches!(definition.kind, Kind::Local | Kind::Parameter)
                && let Some(previous) = previous
                && !matches!(self.def(previous.def).kind, Kind::Local | Kind::Parameter)
            {
                self.shadowed_items.insert(key, previous);
            }
        }
        Ok(def)
    }

    fn allows(&self, access: Access, from: ModuleId) -> bool {
        if access == Access::LIBRARY_PRIVATE {
            return false;
        }
        access.0.is_none_or(|ancestor| {
            if let Some(expansion) = &self.expansion {
                expansion.permits(ancestor, from)
            } else {
                (ancestor.index()..self.modules.get(ancestor).subtree_end as usize)
                    .contains(&from.index())
            }
        })
    }

    fn narrower_access(&self, a: Access, b: Access) -> Access {
        match (a.0, b.0) {
            (None, _) => b,
            (_, None) => a,
            (Some(a_id), Some(b_id)) => {
                if self.modules.get(a_id).depth >= self.modules.get(b_id).depth {
                    a
                } else {
                    b
                }
            }
        }
    }

    fn error(&self, site: Site, message: impl Into<String>) -> Error {
        Error::new(
            site.file,
            self.modules
                .file(site.file)
                .arena
                .node(site.node)
                .span
                .start,
            message,
        )
    }

    fn unwrapped(&self, site: Site) -> Option<Site> {
        let file = self.modules.file(site.file);
        file.unwrap(site.node).map(|node| Site { node, ..site })
    }

    fn syntax(&self, site: Site) -> Syntax {
        self.modules.file(site.file).arena.node(site.node).kind
    }

    fn format_operands(&self, site: Site) -> Option<crate::syntax::Children> {
        let calls = &self.expansion.as_ref()?.format_constructors;
        if calls.is_empty() {
            return None;
        }
        let offset = self.modules.file(site.file).span(site.node).start;
        calls.get(&(site.file, offset)).copied()
    }
}

pub(crate) fn resolve(
    root: Input,
    provider: &mut impl SourceProvider,
    options: &Options,
) -> Result<Graph> {
    let mut names = Names::default();
    let modules = load::load(root, provider, options, &mut names, false)?;
    let mut resolver = collect::Resolver::new(Graph::new(names, modules));
    resolver.run(None)?;
    Ok(resolver.graph)
}

#[cfg(test)]
#[path = "../tests/invariants/names.rs"]
mod tests;
