use crate::fasthash::HashMap;

use crate::literal::number::IntType;
use crate::source::{Missing, Span};

use super::collect::Resolver;
use super::{
    Access, Binding, DefId, Definition, Error, FileId, Graph, Key, Kind, ModuleId, NameId,
    Namespace, ROOT, ROOT_SCOPE, Result, ScopeFlags, ScopeId, Site, SliceLength,
};
use crate::syntax::BinaryOp;

mod assignment;
mod atomic;
pub(super) use atomic::{AtomicHeader, AtomicOp, AtomicOrdering};
mod comparison;
mod memory;
pub(super) use memory::{MemoryHeader, MemoryOp};
mod operators;
pub(super) use assignment::AssignmentHeader;
pub(super) use comparison::{ComparisonHeader, ComparisonMethod, ComparisonTrait};
pub(super) use operators::{Operator, OperatorHeader};

#[derive(Clone, Copy)]
struct LibraryScopes {
    root: ScopeId,
    ops: ScopeId,
    prelude: ScopeId,
}

struct TraitHeader {
    definition: DefId,
    members: ScopeId,
    parameters: ScopeId,
    subject: DefId,
}

#[derive(Default)]
pub(super) struct MethodDemand {
    pub(super) clone_method: bool,
    pub(super) pointer_add: bool,
    pub(super) assignment: bool,
}

#[derive(Default)]
pub(super) struct External {
    aliases: Option<ScopeId>,
    library: Option<LibraryScopes>,
    aliases_by_name: HashMap<NameId, DefId>,
    pub(super) for_loop: Option<Site>,

    slice_module: Option<ScopeId>,
    slice_nominals: [Option<SliceCursorNominal>; 2],
    slice_headers: bool,
    pub(super) slice_method_site: Option<Site>,
    pub(super) demand: MethodDemand,
    clone_scope: Option<ScopeId>,
    clone_members: Option<ScopeId>,
    clone_method: Option<(DefId, DefId)>,
    iteration: Option<(ScopeId, IterationHeader)>,
    range_nominal: Option<(DefId, DefId)>,
    pub(super) range_site: Option<Site>,
    manually_drop_header: Option<ManuallyDropHeader>,
    pub(super) comparison: u8,

    assignments: Vec<(BinaryOp, Site)>,
    pub(super) track_option_ordinal: bool,
    pub(super) track_slice_ordinal: bool,
    option: Option<OptionHeader>,
    result: Option<ResultHeader>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum CallTrait {
    Shared,
    Mutable,
    Once,
}

pub(super) struct CallTraits {
    pub(super) definitions: [DefId; 3],
    pub(super) parameters: [(DefId, DefId); 3],
    pub(super) output: DefId,
}

impl CallTrait {
    pub(super) fn source_method(self) -> (super::source_bindings::Role, &'static str) {
        use super::source_bindings::Role;
        match self {
            Self::Shared => (Role::Fn, "call"),
            Self::Mutable => (Role::FnMut, "call_mut"),
            Self::Once => (Role::FnOnce, "call_once"),
        }
    }

    pub(super) fn async_method(self) -> (super::source_bindings::Role, &'static str) {
        use super::source_bindings::Role;
        match self {
            Self::Shared => (Role::AsyncFn, "async_call"),
            Self::Mutable => (Role::AsyncFnMut, "async_call_mut"),
            Self::Once => (Role::AsyncFnOnce, "async_call_once"),
        }
    }

    pub(super) const ALL: [Self; 3] = [Self::Shared, Self::Mutable, Self::Once];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Shared => "Fn",
            Self::Mutable => "FnMut",
            Self::Once => "FnOnce",
        }
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub(super) fn forwarded(self, mutable: bool) -> Option<Self> {
        match (mutable, self) {
            (false, _) => Some(Self::Shared),
            (true, Self::Shared) => None,
            (true, _) => Some(Self::Mutable),
        }
    }
}

impl Graph {
    /// An explicit extern item introduces a local binding. Through that
    /// binding and through metadata, the crate still has the same root.
    pub(super) fn extern_target(&self, def: DefId) -> DefId {
        self.extern_targets.get(&def).copied().unwrap_or(def)
    }

    pub(super) fn option_builtin_ordinal(&self, def: DefId) -> Option<u32> {
        let (option, _) = self.external_option.as_deref()?;
        let ordinal = u32::try_from(def.index().checked_sub(option.definition.index())?).ok()?;
        (ordinal < 6).then_some(ordinal)
    }

    pub(super) fn option_builtin_definition(&self, ordinal: u32) -> Option<DefId> {
        let (option, _) = self.external_option.as_deref()?;
        [
            option.definition,
            option.parameter,
            option.none.value,
            option.none.type_,
            option.some.value,
            option.some.type_,
        ]
        .get(ordinal as usize)
        .copied()
    }

    pub(super) fn call_trait(&self, def: DefId) -> Option<CallTrait> {
        let definitions = self.call_traits.as_ref()?;
        definitions
            .definitions
            .iter()
            .position(|&candidate| candidate == def)
            .map(|index| CallTrait::ALL[index])
    }

    pub(super) fn auto_marker(&self, def: DefId) -> Option<AutoMarker> {
        let markers = self.auto_markers.as_ref()?;
        AutoMarker::ALL
            .into_iter()
            .find(|&marker| markers[marker as usize] == Some(def))
    }

    pub(super) fn auto_marker_definition(&self, marker: AutoMarker) -> Option<DefId> {
        self.auto_markers.as_ref()?[marker as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum AutoMarker {
    Send,
    Sync,
    Unpin,
    UnwindSafe,
    RefUnwindSafe,
}

impl AutoMarker {
    pub(super) const ALL: [Self; 5] = [
        Self::Send,
        Self::Sync,
        Self::Unpin,
        Self::UnwindSafe,
        Self::RefUnwindSafe,
    ];

    fn named(name: &str) -> Option<Self> {
        match name {
            "Send" => Some(Self::Send),
            "Sync" => Some(Self::Sync),
            "Unpin" => Some(Self::Unpin),
            "UnwindSafe" => Some(Self::UnwindSafe),
            "RefUnwindSafe" => Some(Self::RefUnwindSafe),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Send => "Send",
            Self::Sync => "Sync",
            Self::Unpin => "Unpin",
            Self::UnwindSafe => "UnwindSafe",
            Self::RefUnwindSafe => "RefUnwindSafe",
        }
    }

    fn module(self) -> &'static str {
        match self {
            Self::Send | Self::Sync | Self::Unpin => "marker",
            Self::UnwindSafe | Self::RefUnwindSafe => "panic",
        }
    }

    pub(super) fn unsafe_(self) -> bool {
        matches!(self, Self::Send | Self::Sync)
    }
}

#[derive(Clone, Copy)]
pub(super) struct OptionHeader {
    pub(super) definition: DefId,
    pub(super) parameter: DefId,
    pub(super) none: VariantHeader,
    pub(super) some: VariantHeader,
    pub(super) some_ordinal: usize,
}

#[derive(Clone, Copy)]
pub(super) struct ResultHeader {
    pub(super) definition: DefId,
    pub(super) parameters: [DefId; 2],
    pub(super) variants: [VariantHeader; 2],
}

#[derive(Clone, Copy)]
pub(super) struct IterationHeader {
    pub(super) iterator: IteratorTrait,
    pub(super) into_iterator: IteratorTrait,
    pub(super) into_iter: DefId,
    pub(super) identity: DefId,
    pub(super) identity_parameter: DefId,
    pub(super) identity_ordinal: usize,
    pub(super) reference_next: DefId,
    pub(super) reference_parameter: DefId,
    pub(super) reference_ordinal: usize,
}

#[derive(Clone, Copy)]
pub(super) struct IteratorTrait {
    pub(super) definition: DefId,
    pub(super) subject: DefId,
    pub(super) item: DefId,
    pub(super) method: DefId,
}

#[derive(Clone, Copy)]
pub(super) struct SliceCursorNominal {
    pub(super) definition: DefId,
    pub(super) element: DefId,
}

#[derive(Clone, Copy)]
pub(super) struct SliceCursorHeader {
    pub(super) nominal: SliceCursorNominal,
    pub(super) slice: DefId,
    pub(super) array: DefId,
    pub(super) next: DefId,
    pub(super) inherent: DefId,
    pub(super) application: [[DefId; 2]; 3],
    pub(super) inherent_element: DefId,
    pub(super) ordinals: [usize; 4],
}

#[derive(Clone, Copy)]
pub(super) struct CloneHeader {
    pub(super) definition: DefId,
    pub(super) subject: DefId,
    pub(super) method: DefId,
    pub(super) cursor_clone: DefId,
    pub(super) cursor_parameter: DefId,
    pub(super) ordinal: usize,
}

#[derive(Clone, Copy)]
pub(super) struct RangeHeader {
    pub(super) definition: DefId,
    pub(super) element: DefId,
    pub(super) methods: [RangeMethod; 12],
}

pub(super) const RANGE_WIDTHS: [IntType; 12] = [
    IntType::U8,
    IntType::U16,
    IntType::U32,
    IntType::U64,
    IntType::U128,
    IntType::Usize,
    IntType::I8,
    IntType::I16,
    IntType::I32,
    IntType::I64,
    IntType::I128,
    IntType::Isize,
];

#[derive(Clone, Copy)]
pub(super) struct RangeMethod {
    pub(super) owner: DefId,
    pub(super) item: DefId,
    pub(super) next: DefId,
    pub(super) ordinal: usize,
}

#[derive(Clone, Copy)]
pub(super) struct ManuallyDropHeader {
    pub(super) definition: DefId,
    pub(super) element: DefId,
    pub(super) new: DefId,
    pub(super) ordinal: usize,
}

#[derive(Clone, Copy)]
pub(super) struct VariantHeader {
    pub(super) value: DefId,
    pub(super) type_: DefId,
}

impl VariantHeader {
    pub(in crate::names) fn contains(self, def: DefId) -> bool {
        self.value == def || self.type_ == def
    }
}

impl Resolver {
    pub(super) fn tracks_parameter_ordinals(&self) -> bool {
        self.external.track_option_ordinal && self.external.option.is_none()
            || self.external.track_slice_ordinal && self.graph.slice_length.is_none()
    }

    pub(super) fn install_proc_macro_externs(
        &mut self,
        hosts: &dyn crate::procedural::Hosts,
    ) -> Result {
        for name in hosts.crate_names() {
            let alias = self.graph.names.intern(name);
            if self.graph.extern_aliases.contains_key(&alias) {
                return Err(Error::new(
                    FileId::new(0),
                    0,
                    "procedural macro crate conflicts with a library dependency",
                ));
            }
            let crate_scope = self.synthetic_scope();
            let def = self.graph.new_def(Definition {
                name: alias,
                scope: ROOT_SCOPE,
                access: Access::PUBLIC,
                site: None,
                members: Some(crate_scope),
                namespace: Namespace::Type,
                // A proc-macro dependency has a root module, just like a
                // library. Re-exporting it publishes that module and its
                // entries, each carrying the defining host's identity.
                kind: Kind::Module,
            });
            self.graph.extern_aliases.insert(alias, def);
            let identity: Box<str> = hosts
                .identity(name)
                .ok_or(crate::source::Missing("procedural macro host identity"))?
                .into();
            let mut exported = crate::fasthash::HashSet::default();
            for (name, _, _) in hosts
                .exports(name)
                .ok_or(crate::source::Missing("procedural macro exports"))?
            {
                if !exported.insert(name) {
                    continue;
                }
                let def = self.synthetic(crate_scope, Namespace::Macro, Kind::Macro, name, None);
                self.graph
                    .procedural_macros
                    .get_or_insert_with(Box::default)
                    .insert(def, identity.clone());
            }
        }
        Ok(())
    }

    fn synthetic_scope(&mut self) -> ScopeId {
        self.graph.new_scope(ROOT, None, ScopeFlags::BARRIER)
    }

    fn synthetic(
        &mut self,
        scope: ScopeId,
        namespace: Namespace,
        kind: Kind,
        name: &str,
        members: Option<ScopeId>,
    ) -> DefId {
        let name = self.graph.names.intern(name);
        let def = self.graph.new_def(Definition {
            name,
            scope,
            access: Access::PUBLIC,
            site: None,
            members,
            namespace,
            kind,
        });
        let key = Key {
            context: 0,
            scope,
            namespace,
            name,
        };
        self.graph.put_binding(key, Some(Self::fallback(def)));
        def
    }

    fn synthetic_names(
        &mut self,
        scope: ScopeId,
        namespace: Namespace,
        kind: Kind,
        names: &[&str],
    ) {
        for name in names {
            self.synthetic(scope, namespace, kind, name, None);
        }
    }

    fn init_library(&mut self) -> ScopeId {
        self.library_scopes().root
    }

    fn library_scopes(&mut self) -> LibraryScopes {
        if let Some(scopes) = self.external.library {
            return scopes;
        }
        let prelude = self.synthetic_scope();
        let library = self.synthetic_scope();
        let ops = self.synthetic_scope();
        let scopes = LibraryScopes {
            root: library,
            ops,
            prelude,
        };
        self.external.library = Some(scopes);
        if self.graph.bootstrap_library() {
            self.graph.language_drop =
                Some(self.synthetic(ops, Namespace::Type, Kind::BuiltinTrait, "Drop", None));
        }
        self.synthetic(library, Namespace::Type, Kind::Module, "ops", Some(ops));
        self.synthetic(
            prelude,
            Namespace::Type,
            Kind::Module,
            "core",
            Some(library),
        );
        if !self.graph.modules.no_std {
            self.synthetic(prelude, Namespace::Type, Kind::Module, "std", Some(library));
        }
        scopes
    }

    pub(super) fn extern_crate(
        &mut self,
        site: Site,
        scope: ScopeId,
        access: Access,
        spelling: Span,
        alias: Option<Span>,
    ) -> Result {
        let original = self.span_name(site.file, spelling);
        let name = alias.map_or(original, |alias| self.span_name(site.file, alias));
        let bind = self.graph.names.get(name) != "_";
        let target = self.graph.extern_aliases.get(&original).copied();
        let members = match self.graph.names.get(original) {
            _ if let Some(target) = target => self.graph.def(target).members,
            "self" => Some(ROOT_SCOPE),
            "core" | "std" if self.graph.bootstrap_library() => Some(self.init_library()),
            missing if self.graph.source_client() => {
                return Err(self
                    .graph
                    .error(site, format!("can't find crate for `{missing}`")));
            }
            _ => None,
        };
        let def = self.item_definition(
            site,
            scope,
            access,
            Kind::ExternCrate,
            Namespace::Type,
            name,
            members,
            bind,
        )?;
        if let Some(target) = target {
            self.graph.extern_targets.insert(def, target);
        }
        if bind && scope == ROOT_SCOPE {
            let prelude = if let Some(library) = self.external.library
                && members == Some(library.root)
            {
                library.prelude
            } else if let Some(scope) = self.external.aliases {
                scope
            } else {
                let scope = self.synthetic_scope();
                self.external.aliases = Some(scope);
                scope
            };
            self.external.aliases_by_name.insert(name, def);
            self.graph.put_binding(
                Key {
                    context: 0,
                    scope: prelude,
                    namespace: Namespace::Type,
                    name,
                },
                Some(Self::fallback(def)),
            );
        }
        Ok(())
    }

    // In the 2015 edition the injected crate is a root item. Metadata
    // clients already install this binding, but standalone runs use the
    // bootstrap declarations. Only the selected library is injected.
    pub(super) fn legacy_injected(
        &mut self,
        namespace: Namespace,
        name: NameId,
    ) -> Option<Binding> {
        if namespace != Namespace::Type
            || !self.graph.bootstrap_library()
            || self.graph.edition() != crate::edition::Edition::E2015
        {
            return None;
        }
        let library = if self.graph.modules.no_std {
            "core"
        } else {
            "std"
        };
        if self.graph.names.get(name) != library {
            return None;
        }
        let mut binding = self.extern_head(ROOT, name, true)?;
        binding.access = Access::local(ROOT);
        Some(binding)
    }

    pub(super) fn extern_head(
        &mut self,
        module: ModuleId,
        name: NameId,
        absolute: bool,
    ) -> Option<Binding> {
        if !absolute && self.graph.modules.get(module).no_prelude {
            return None;
        }
        if let Some(&def) = self.external.aliases_by_name.get(&name) {
            return Some(Binding {
                access: self.graph.def(def).access,
                ..Self::fallback(def)
            });
        }
        if let Some(&def) = self.graph.extern_aliases.get(&name) {
            return Some(Self::fallback(def));
        }
        let word = self.graph.names.get(name);
        if !self.graph.bootstrap_library()
            || word != "core" && (word != "std" || self.graph.modules.no_std)
        {
            return None;
        }
        let scopes = self.library_scopes();
        self.graph.binding(Key {
            context: 0,
            scope: scopes.prelude,
            namespace: Namespace::Type,
            name,
        })
    }

    pub(super) fn prelude_head(&mut self, module: ModuleId, name: NameId) -> Option<Binding> {
        if !self.graph.bootstrap_library() || self.graph.modules.get(module).no_prelude {
            return None;
        }
        let word = self.graph.names.get(name);
        if let Some(kind) = ComparisonTrait::named(word) {
            return self
                .graph
                .comparison
                .as_ref()?
                .declaration(kind)
                .map(|header| Self::fallback(header.definition));
        }
        if let Some(marker) = AutoMarker::named(word).filter(|marker| marker.module() == "marker") {
            let library = self.init_library();
            let scope = self.library_module(library, marker.module())?;
            return Some(Self::fallback(self.auto_marker_member(scope, marker)));
        }
        let path = match word {
            "Drop" => {
                self.init_library();
                return self.graph.language_drop.map(Self::fallback);
            }
            "Copy" | "Sized" => "marker",
            "Clone" => "clone",
            "Iterator" | "IntoIterator" => "iter",
            _ => return None,
        };
        let library = self.init_library();
        let scope = if path == "iter" {
            self.visible_iteration_module(library)
        } else {
            self.library_module(library, path)?
        };
        self.graph.binding(Key {
            context: 0,
            scope,
            namespace: Namespace::Type,
            name,
        })
    }

    fn auto_marker_member(&mut self, scope: ScopeId, marker: AutoMarker) -> DefId {
        if let Some(def) = self.graph.auto_marker_definition(marker) {
            return def;
        }
        let def = self.synthetic(
            scope,
            Namespace::Type,
            Kind::BuiltinTrait,
            marker.name(),
            None,
        );
        self.graph.auto_markers.get_or_insert_with(Box::default)[marker as usize] = Some(def);
        def
    }

    pub(super) fn external_member(&mut self, key: Key) {
        if Some(key.scope) == self.external.library.map(|s| s.ops)
            && key.namespace == Namespace::Type
            && self.graph.names.get(key.name) == "Range"
        {
            self.range_nominal();
        }
        if Some(key.scope) == self.external.library.map(|s| s.ops)
            && key.namespace == Namespace::Type
            && self.graph.expansion.is_some()
            && let Some(kind) = CallTrait::named(self.graph.names.get(key.name))
        {
            self.call_trait_header(kind);
            return;
        }
        let Some(LibraryScopes { root: library, .. }) = self.external.library else {
            return;
        };
        if key.scope == library
            && key.namespace == Namespace::Macro
            && self.graph.names.get(key.name) == "option_env"
        {
            if self.graph.binding(key).is_none() {
                self.synthetic(
                    library,
                    Namespace::Macro,
                    Kind::BuiltinMacro,
                    "option_env",
                    None,
                );
            }
            return;
        }
        if Some(key.scope) == self.external.clone_members
            && key.namespace == Namespace::Value
            && self.graph.names.get(key.name) == "clone"
            && self.external.clone_method.is_none()
        {
            self.publish_clone_method(key.scope);
        }
        if key.namespace != Namespace::Type {
            return;
        }
        if let Some(ordering) = self.graph.atomic_ordering.as_deref()
            && key.scope == ordering.module
            && self.graph.names.get(key.name) == "AtomicU32"
        {
            self.atomic_module(ordering.source, true);
        }
        self.operator_member(key);
        self.comparison_member(key);
        if Some(key.scope) == self.external.slice_module {
            let mutable = match self.graph.names.get(key.name) {
                "Iter" => false,
                "IterMut" => true,
                _ => return,
            };
            self.slice_cursor_nominal(key.scope, mutable);
            return;
        }
        if key.scope != library {
            if let Some(marker) = AutoMarker::named(self.graph.names.get(key.name))
                && self.existing_library_module(library, marker.module()) == Some(key.scope)
            {
                self.auto_marker_member(key.scope, marker);
            }
            return;
        }
        match self.graph.names.get(key.name) {
            "marker" => {
                self.library_module(library, "marker");
            }
            "clone" => {
                self.library_module(library, "clone");
            }
            "panic" => {
                self.library_module(library, "panic");
            }
            "iter" => {
                self.visible_iteration_module(library);
            }
            "slice" => {
                if self.graph.expansion.is_none() {
                    self.slice_iteration_headers(library, None);
                } else {
                    self.slice_module(library);
                }
            }
            "option" => {
                self.option_header(key.scope);
            }
            "primitive" => self.primitive_module(library),
            "result" => {
                self.result_header(library);
            }
            "mem" => {
                self.manually_drop_header(library);
            }
            _ => {}
        }
    }

    fn primitive_module(&mut self, library: ScopeId) {
        if self.existing_library_module(library, "primitive").is_some() {
            return;
        }
        let scope = self.synthetic_scope();
        self.synthetic(
            library,
            Namespace::Type,
            Kind::Module,
            "primitive",
            Some(scope),
        );
        for (&name, &def) in &self.primitives {
            self.graph.put_binding(
                Key {
                    context: 0,
                    scope,
                    namespace: Namespace::Type,
                    name,
                },
                Some(Self::fallback(def)),
            );
        }
    }

    pub(super) fn external_glob(&mut self, scope: ScopeId) {
        if Some(scope) == self.external.library.map(|s| s.root) {
            self.library_module(scope, "marker");
            self.library_module(scope, "clone");
            self.visible_iteration_module(scope);
        }
        if Some(scope) == self.external.library.map(|s| s.ops) && self.graph.expansion.is_some() {
            self.call_trait_header(CallTrait::Shared);
        }
        if Some(scope) == self.external.slice_module {
            for mutable in [false, true] {
                self.slice_cursor_nominal(scope, mutable);
            }
        }
        self.operator_glob(scope);
        if let Some(LibraryScopes { root: library, .. }) = self.external.library {
            for marker in AutoMarker::ALL {
                if self.graph.names.find(marker.name()).is_some()
                    && self.existing_library_module(library, marker.module()) == Some(scope)
                {
                    self.auto_marker_member(scope, marker);
                }
            }
        }
    }

    pub(super) fn declare_callable_builtins(&mut self) {
        self.init_library();
        self.call_trait_header(CallTrait::Shared);
    }

    pub(super) fn declare_auto_builtins(&mut self, markers: u8) -> Result {
        let library = self.init_library();
        for marker in AutoMarker::ALL {
            if markers & (1 << marker as usize) != 0 {
                let scope = self
                    .library_module(library, marker.module())
                    .ok_or(Missing("auto trait module"))?;
                self.auto_marker_member(scope, marker);
            }
        }
        Ok(())
    }

    fn call_trait_header(&mut self, kind: CallTrait) -> DefId {
        if let Some(header) = &self.graph.call_traits {
            return header.definitions[kind as usize];
        }

        let scope = self.library_scopes().ops;
        let headers = CallTrait::ALL.map(|kind| {
            let members = self.synthetic_scope();
            let definition = self.synthetic(
                scope,
                Namespace::Type,
                Kind::BuiltinTrait,
                kind.name(),
                Some(members),
            );
            let subject = self.synthetic(members, Namespace::Type, Kind::SelfType, "Self", None);
            let arguments = self.synthetic(members, Namespace::Type, Kind::Generic, "Args", None);
            (definition, (subject, arguments), members)
        });
        let output = self.synthetic(
            headers[CallTrait::Once as usize].2,
            Namespace::Type,
            Kind::Alias,
            "Output",
            None,
        );
        let definitions = headers.map(|(definition, _, _)| definition);
        self.graph.call_traits = Some(Box::new(CallTraits {
            definitions,
            parameters: headers.map(|(_, parameters, _)| parameters),
            output,
        }));
        definitions[kind as usize]
    }

    pub(super) fn expanded_prelude_head(
        &mut self,
        module: ModuleId,
        name: NameId,
        namespace: Namespace,
        mut watch: impl FnMut(Key),
    ) -> Option<Binding> {
        if self.graph.modules.get(module).no_prelude || self.graph.expansion.is_none() {
            return None;
        }
        if let Some(scope) = self.graph.source_prelude_scope() {
            let key = Key {
                context: 0,
                scope,
                name,
                namespace,
            };
            watch(key);
            return self.graph.binding(key);
        }
        let name = self.graph.names.get(name);
        if namespace == Namespace::Type
            && let Some(kind) = CallTrait::named(name)
        {
            self.init_library();
            return Some(Self::fallback(self.call_trait_header(kind)));
        }
        if let Some(index) = match (namespace, name) {
            (Namespace::Type, "Result") => Some(0),
            (Namespace::Value, "Ok") => Some(1),
            (Namespace::Value, "Err") => Some(2),
            _ => None,
        } {
            let library = self.init_library();
            let result = self.result_header(library);
            let def = [
                result.definition,
                result.variants[0].value,
                result.variants[1].value,
            ][index];
            return Some(Self::fallback(def));
        }
        let select: fn(OptionHeader) -> DefId = match (namespace, name) {
            (Namespace::Type, "Option") => |option| option.definition,
            (Namespace::Value, "None") => |option| option.none.value,
            (Namespace::Value, "Some") => |option| option.some.value,
            _ => return None,
        };
        let library = self.init_library();
        Some(Self::fallback(select(self.option_header(library))))
    }

    pub(super) fn optional_environment_constructor(&mut self, site: Site) -> Option<DefId> {
        use super::source_bindings::Role;

        let present = *self
            .graph
            .expansion
            .as_ref()?
            .optional_environment
            .get(&site)?;
        if let Some(option) = self.graph.role(Role::Option) {
            let (variant, namespace) = if present {
                (Role::OptionSome, Namespace::Type)
            } else {
                (Role::OptionNone, Namespace::Value)
            };
            let variant = self.graph.def(self.graph.role(variant)?);
            return self
                .graph
                .binding(Key {
                    context: 0,
                    scope: self.graph.def(option).members?,
                    name: variant.name,
                    namespace,
                })
                .map(|binding| binding.def);
        }
        let library = self.init_library();
        let option = self.option_header(library);
        Some(if present {
            option.some.type_
        } else {
            option.none.value
        })
    }

    pub(super) fn record_library_value_reference(&mut self, site: Site, def: DefId) {
        if self.graph.external_option.is_none()
            && let Some(option) = self.external.option
            && (option.definition == def || option.none.contains(def) || option.some.contains(def))
        {
            self.graph.external_option = Some(Box::new((option, site)));
        }
        if self.graph.external_result.is_none()
            && let Some(result) = self.external.result
            && (result.definition == def
                || result.variants.iter().any(|variant| variant.contains(def)))
        {
            self.graph.external_result = Some(Box::new((result, site)));
        }
        if self.graph.iteration.is_none()
            && let Some((_, header)) = self.external.iteration
            && [header.iterator, header.into_iterator]
                .iter()
                .any(|owner| [owner.definition, owner.item, owner.method].contains(&def))
        {
            self.demand_iteration(site);
        }
        if self
            .external
            .range_nominal
            .is_some_and(|(range, _)| range == def)
        {
            self.external.range_site.get_or_insert(site);
        }
        if self.graph.manually_drop.is_none()
            && let Some(header) = self.external.manually_drop_header
            && (header.definition == def || header.new == def)
        {
            self.graph.manually_drop = Some(Box::new((header, site)));
        }
    }

    fn manually_drop_header(&mut self, library: ScopeId) {
        use Kind::{Function, Generic, SelfType, Struct};

        use Namespace::{Type, Value};

        if self.external.manually_drop_header.is_some() {
            return;
        }

        let module = self.synthetic_scope();
        self.synthetic(library, Type, Kind::Module, "mem", Some(module));
        let members = self.synthetic_scope();
        let definition = self.synthetic(module, Type, Struct, "ManuallyDrop", Some(members));
        let parameters = self.synthetic_scope();
        let element = self.synthetic(parameters, Type, Generic, "T", None);
        let new = self.synthetic(members, Value, Function, "new", None);
        let impl_parameters = self.synthetic_scope();
        self.synthetic(impl_parameters, Type, SelfType, "Self", None);
        self.synthetic(impl_parameters, Type, Generic, "T", None);
        self.external.manually_drop_header = Some(ManuallyDropHeader {
            definition,
            element,
            new,
            ordinal: self.prelude_declaration_number(new),
        });
    }

    fn demand_range(&mut self, site: Site) {
        self.demand_iteration(site);
        let (definition, element) = self.range_nominal();
        let methods = RANGE_WIDTHS.map(|_| {
            let scope = self.synthetic_scope();
            let owner = self.synthetic(scope, Namespace::Type, Kind::SelfType, "Self", None);
            let item = self.synthetic(scope, Namespace::Type, Kind::Alias, "Item", None);
            let next = self.synthetic(scope, Namespace::Value, Kind::Function, "next", None);
            RangeMethod {
                owner,
                item,
                next,
                ordinal: self.prelude_declaration_number(next),
            }
        });
        self.graph.range = Some(Box::new((
            RangeHeader {
                definition,
                element,
                methods,
            },
            site,
        )));
    }

    fn range_nominal(&mut self) -> (DefId, DefId) {
        use Kind::{Generic, Struct};

        use Namespace::Type;

        if let Some(nominal) = self.external.range_nominal {
            return nominal;
        }

        let ops = self.library_scopes().ops;
        let fields = self.synthetic_scope();
        let definition = self.synthetic(ops, Type, Struct, "Range", Some(fields));
        let parameters = self.synthetic_scope();
        let element = self.synthetic(parameters, Type, Generic, "T", None);
        let nominal = (definition, element);
        self.external.range_nominal = Some(nominal);
        nominal
    }

    pub(super) fn demand_iteration(&mut self, site: Site) {
        if self.graph.has_source_sysroot()
            || self.graph.expansion.is_none()
            || self.graph.iteration.is_some()
        {
            return;
        }
        let (_, header) = self.iteration_headers();
        self.graph.iteration = Some(Box::new((header, site)));
        if self.graph.external_option.is_none() {
            let library = self.init_library();
            let option = self.option_header(library);
            self.graph.external_option = Some(Box::new((option, site)));
        }
    }

    fn library_module(&mut self, library: ScopeId, path: &str) -> Option<ScopeId> {
        let traits: &[&str] = match path {
            "marker" => &["Copy", "Sized"],
            "clone" => &["Clone"],
            "panic" => &[],
            _ => return None,
        };
        // Intern module names after their declarations, preserving their
        // position relative to traits that are absent from the source.
        let canonical_clone = path == "clone" && self.graph.expansion.is_some();
        if let Some(scope) = self.existing_library_module(library, path) {
            return Some(scope);
        }
        let scope = self.synthetic_scope();
        if canonical_clone {
            let members = self.synthetic_scope();
            self.synthetic(
                scope,
                Namespace::Type,
                Kind::BuiltinTrait,
                "Clone",
                Some(members),
            );
            self.external.clone_scope = Some(scope);
            self.external.clone_members = Some(members);
        } else {
            self.synthetic_names(scope, Namespace::Type, Kind::BuiltinTrait, traits);
        }
        self.synthetic(library, Namespace::Type, Kind::Module, path, Some(scope));
        Some(scope)
    }

    fn publish_clone_method(&mut self, members: ScopeId) -> (DefId, DefId) {
        use Namespace::{Type, Value};
        let parameters = self.synthetic_scope();
        let subject = self.synthetic(parameters, Type, Kind::Generic, "Self", None);
        let method = self.synthetic(members, Value, Kind::Function, "clone", None);
        self.external.clone_method = Some((subject, method));
        (subject, method)
    }

    fn finish_clone_hook(&mut self) -> Result {
        use Kind::{Function, Generic, SelfType};

        use Namespace::{Type, Value};

        if !self.external.demand.clone_method && self.external.clone_method.is_none() {
            return Ok(());
        }

        let library = self.init_library();
        let scope = self
            .library_module(library, "clone")
            .ok_or(Missing("clone module"))?;
        let name = self.graph.names.intern("Clone");
        let definition = self
            .graph
            .binding(Key {
                context: 0,
                scope,
                namespace: Type,
                name,
            })
            .ok_or(Missing("Clone trait binding"))?
            .def;
        let (subject, method) = if let Some(method) = self.external.clone_method {
            method
        } else {
            self.publish_clone_method(
                self.external
                    .clone_members
                    .ok_or(Missing("Clone trait members"))?,
            )
        };
        let implementation = self.synthetic_scope();
        self.synthetic(implementation, Type, SelfType, "Self", None);
        let cursor_parameter = self.synthetic(implementation, Type, Generic, "T", None);
        self.synthetic(implementation, Type, Kind::Lifetime, "a", None);
        let cursor_clone = self.synthetic(implementation, Value, Function, "clone", None);
        self.graph.clone_hook = Some(Box::new(CloneHeader {
            definition,
            subject,
            method,
            cursor_clone,
            cursor_parameter,
            ordinal: self.prelude_declaration_number(cursor_clone),
        }));
        Ok(())
    }

    pub(super) fn reserve_slice_clone_prefix(&mut self, owner: DefId, member: Site) {
        if self.graph.expansion.is_some()
            && self.external.slice_nominals[0].is_some_and(|cursor| cursor.definition == owner)
        {
            let file = self.graph.modules.file(member.file);
            if matches!(
                file.source.spelling(file.span(member.node)),
                "clone" | "r#clone"
            ) {
                let library = self.init_library();
                self.library_module(library, "clone");
            }
        }
    }

    fn existing_library_module(&self, library: ScopeId, path: &str) -> Option<ScopeId> {
        let name = self.graph.names.find(path)?;
        let binding = self.graph.binding(Key {
            context: 0,
            scope: library,
            namespace: Namespace::Type,
            name,
        })?;
        self.graph.def(binding.def).members
    }

    pub(super) fn prepare_extern_path(
        &mut self,
        source: Site,
        scope: ScopeId,
        names: &[NameId],
        absolute: bool,
        import_owner: Option<Site>,
    ) {
        let import = import_owner.is_some();
        let Some(&first) = names.first() else { return };
        let module = self.graph.scope(scope).module;
        if !absolute && !self.graph.modules.get(module).no_prelude {
            if let Some(kind) = ComparisonTrait::named(self.graph.names.get(first)) {
                if self
                    .lexical(scope, first, Namespace::Type, import, |_| {})
                    .is_ok_and(|binding| binding.is_none())
                {
                    self.demand_comparison(source, kind);
                }
            } else if names.len() == 2
                && self.primitives.contains_key(&first)
                && let Some(method) = ComparisonMethod::named(self.graph.names.get(names[1]))
            {
                self.demand_comparison(source, method.owner());
            }
        }
        if names.len() > 1 || absolute || import {
            let head = self.extern_head(module, first, absolute);
            if import
                && let Some(&member) = names.get(1)
                && matches!(self.graph.names.get(member), "iter" | "slice")
            {
                let local = (!absolute)
                    .then(|| self.lexical(scope, first, Namespace::Type, true, |_| {}))
                    .and_then(|result| result.ok().flatten());
                if let Some(LibraryScopes { root: library, .. }) = self.external.library
                    && local
                        .or(head)
                        .is_some_and(|binding| self.graph.def(binding.def).members == Some(library))
                {
                    self.external_member(Key {
                        context: 0,
                        scope: library,
                        name: member,
                        namespace: Namespace::Type,
                    });
                }
            }
            if import
                && head.is_some()
                && names
                    .get(1)
                    .is_some_and(|&name| self.graph.names.get(name) == "ops")
                && let (Some(scope), Some(&name)) =
                    (self.external.library.map(|s| s.ops), names.get(2))
            {
                self.operator_member(Key {
                    context: 0,
                    scope,
                    name,
                    namespace: Namespace::Type,
                });
                if self.graph.names.get(name) == "Range" {
                    self.range_nominal();
                }
            }
            if let Some(&segment) = names.get(1)
                && matches!(self.graph.names.get(segment), "cmp" | "sync" | "ptr")
            {
                let local = (!absolute)
                    .then(|| self.lexical(scope, first, Namespace::Type, import, |_| {}))
                    .and_then(|result| result.ok().flatten());
                if let Some(binding) = local.or(head)
                    && let Some(LibraryScopes { root: library, .. }) = self.external.library
                    && self.graph.def(binding.def).members == Some(library)
                {
                    if self.graph.names.get(segment) == "ptr" {
                        self.memory_module(library, source);
                    } else if self.graph.names.get(segment) == "sync" {
                        let storage = names
                            .get(3)
                            .is_some_and(|&name| self.graph.names.get(name) == "AtomicU32")
                            || import && names.len() <= 3;
                        self.atomic_module(import_owner.unwrap_or(source), storage);
                    } else if self.graph.bootstrap_library() {
                        let scope = self.comparison_module(source);
                        if let Some(&name) = names.get(2) {
                            self.comparison_member(Key {
                                context: 0,
                                scope,
                                name,
                                namespace: Namespace::Type,
                            });
                        } else if import {
                            self.demand_ordering(source);
                        }
                    }
                }
            }
            if import
                && names.len() == 2
                && let Some(scope) = head.and_then(|binding| self.graph.def(binding.def).members)
                && self.graph.names.get(names[1]) == "option_env"
            {
                self.external_member(Key {
                    context: 0,
                    scope,
                    name: names[1],
                    namespace: Namespace::Macro,
                });
                if Some(scope) == self.external.library.map(|s| s.root)
                    && self
                        .graph
                        .expansion
                        .as_ref()
                        .is_some_and(|expanded| !expanded.optional_environment.is_empty())
                {
                    self.option_header(scope);
                }
            }
            if import
                && let Some(&second) = names.get(1)
                && matches!(
                    self.graph.names.get(second),
                    "marker" | "clone" | "panic" | "option" | "mem"
                )
            {
                let local = (self.graph.expansion.is_some()
                    && !absolute
                    && self.graph.names.get(second) == "clone")
                    .then(|| self.lexical(scope, first, Namespace::Type, true, |_| {}))
                    .and_then(|result| result.ok().flatten());
                if let Some(scope) = local
                    .or(head)
                    .and_then(|binding| self.graph.def(binding.def).members)
                    && Some(scope) == self.external.library.map(|s| s.root)
                {
                    self.external_member(Key {
                        context: 0,
                        scope,
                        name: second,
                        namespace: Namespace::Type,
                    });
                    if let Some(&third) = names.get(2)
                        && let Some(member_scope) =
                            self.existing_library_module(scope, self.graph.names.get(second))
                    {
                        self.external_member(Key {
                            context: 0,
                            scope: member_scope,
                            name: third,
                            namespace: Namespace::Type,
                        });
                    }
                }
            }
        } else if !matches!(self.graph.names.get(first), "Iterator" | "IntoIterator") {
            self.prelude_head(module, first);
        }
    }

    pub(super) fn record_slice_length(&mut self, source: Site) {
        let scope = self.synthetic_scope();
        let owner = self.synthetic(scope, Namespace::Type, Kind::SelfType, "Self", None);
        let method = self.synthetic(scope, Namespace::Value, Kind::Function, "len", None);
        let element = self.synthetic(scope, Namespace::Type, Kind::Generic, "T", None);
        self.graph.slice_length = Some(SliceLength {
            ordinal: self.prelude_declaration_number(method),
            owner,
            method,
            element,
            source,
        });
    }

    pub(super) fn reserve_pointer_add_members(&mut self) {
        if self.graph.pointer_add.is_some()
            || !self.graph.bootstrap_library()
            || self.graph.requests_feature("no_core")
        {
            return;
        }
        // The const and mutable raw-pointer inherent declarations precede
        // trait qualification of the same member in the library prelude.
        self.graph.pointer_add = Some([false, true].map(|_| {
            let scope = self.synthetic_scope();
            let owner = self.synthetic(scope, Namespace::Type, Kind::SelfType, "Self", None);
            let method = self.synthetic(scope, Namespace::Value, Kind::Function, "add", None);
            let element = self.synthetic(scope, Namespace::Type, Kind::Generic, "T", None);
            self.graph
                .source_intrinsics
                .push((method, super::source_bindings::SourceIntrinsic::Offset));
            super::PointerAdd {
                owner,
                method,
                element,
            }
        }));
    }

    fn prelude_declaration_number(&self, definition: DefId) -> usize {
        // Parameter definitions precede the remainder of a signature.
        // Install their lexical bindings once signature lookup is done.
        definition.index() + self.pending_bindings.len() - self.skipped_parameter_bindings
    }

    pub(super) fn finish_external(&mut self) -> Result {
        if self.external.demand.pointer_add {
            self.reserve_pointer_add_members();
        }
        if self.graph.bootstrap_library() && self.external.comparison != 0 {
            let root = self.graph.modules.get(ROOT);
            let arena = &self.graph.modules.file(root.file).arena;
            if let Some(node) = arena.child_at(root.items, 0) {
                let kind = if self.external.comparison & 2 == 0 {
                    ComparisonTrait::PartialEq
                } else {
                    ComparisonTrait::PartialOrd
                };
                self.install_comparison(
                    Site {
                        file: root.file,
                        node,
                    },
                    kind,
                );
            }
        }
        self.assignment_headers();
        if self.graph.expansion.is_none() && self.external.for_loop.is_some() {
            let library = self.init_library();
            self.slice_iteration_headers(library, None);
        }
        if self.graph.expansion.is_some() {
            let root = self.graph.modules.get(ROOT);
            let arena = &self.graph.modules.file(root.file).arena;
            let cursor_site = self
                .external
                .for_loop
                .or(self.external.slice_method_site)
                .or_else(|| {
                    self.external
                        .slice_module
                        .is_some()
                        .then(|| {
                            arena.child_at(root.items, 0).map(|node| Site {
                                file: root.file,
                                node,
                            })
                        })
                        .flatten()
                });
            if let Some(site) = cursor_site.filter(|_| self.graph.bootstrap_library()) {
                self.demand_iteration(site);
                let library = self.init_library();
                self.slice_iteration_headers(library, Some(site));
            }
            if let Some(site) = self.external.range_site {
                self.demand_range(site);
            }
            self.finish_clone_hook()?;
            self.finish_derived_comparison();
        }
        Ok(())
    }

    fn visible_iteration_module(&mut self, library: ScopeId) -> ScopeId {
        let (iter, _) = self.iteration_headers();
        if self.graph.expansion.is_none() {
            self.slice_iteration_headers(library, None);
        }
        iter
    }

    fn option_header(&mut self, library: ScopeId) -> OptionHeader {
        if let Some(option) = self.external.option {
            return option;
        }
        let option = self.synthetic_scope();
        self.synthetic(
            library,
            Namespace::Type,
            Kind::Module,
            "option",
            Some(option),
        );
        let variants = self.synthetic_scope();
        let definition = self.synthetic(
            option,
            Namespace::Type,
            Kind::Enum,
            "Option",
            Some(variants),
        );
        let params = self.synthetic_scope();
        let parameter = self.synthetic(params, Namespace::Type, Kind::Generic, "T", None);
        let none = self.synthetic_variant(variants, "None");
        let some = self.synthetic_variant(variants, "Some");
        let option = OptionHeader {
            definition,
            parameter,
            none,
            some,
            some_ordinal: self.prelude_declaration_number(some.value),
        };
        self.external.option = Some(option);
        option
    }

    pub(super) fn declare_option_builtin(&mut self, source: Site) {
        let library = self.init_library();
        let option = self.option_header(library);
        self.graph
            .external_option
            .get_or_insert_with(|| Box::new((option, source)));
    }

    fn result_header(&mut self, library: ScopeId) -> ResultHeader {
        if let Some(result) = self.external.result {
            return result;
        }
        let module = self.synthetic_scope();
        self.synthetic(
            library,
            Namespace::Type,
            Kind::Module,
            "result",
            Some(module),
        );
        let members = self.synthetic_scope();
        let definition =
            self.synthetic(module, Namespace::Type, Kind::Enum, "Result", Some(members));
        let params = self.synthetic_scope();
        let parameters = ["T", "E"]
            .map(|name| self.synthetic(params, Namespace::Type, Kind::Generic, name, None));
        let variants = ["Ok", "Err"].map(|name| self.synthetic_variant(members, name));
        let result = ResultHeader {
            definition,
            parameters,
            variants,
        };
        self.external.result = Some(result);
        result
    }

    fn synthetic_variant(&mut self, scope: ScopeId, name: &str) -> VariantHeader {
        VariantHeader {
            value: self.synthetic(scope, Namespace::Value, Kind::Variant, name, None),
            type_: self.synthetic(scope, Namespace::Type, Kind::Variant, name, None),
        }
    }

    fn trait_header(&mut self, scope: ScopeId, name: &str) -> TraitHeader {
        let members = self.synthetic_scope();
        let definition = self.synthetic(
            scope,
            Namespace::Type,
            Kind::BuiltinTrait,
            name,
            Some(members),
        );
        let parameters = self.synthetic_scope();
        let subject = self.synthetic(parameters, Namespace::Type, Kind::Generic, "Self", None);
        TraitHeader {
            definition,
            members,
            parameters,
            subject,
        }
    }

    fn rhs_parameter(&mut self, header: &TraitHeader) -> DefId {
        self.synthetic(
            header.parameters,
            Namespace::Type,
            Kind::Generic,
            "Rhs",
            None,
        )
    }

    fn ordering_header(&mut self, scope: ScopeId) -> (DefId, [VariantHeader; 3]) {
        let variants = self.synthetic_scope();
        let definition = self.synthetic(
            scope,
            Namespace::Type,
            Kind::Enum,
            "Ordering",
            Some(variants),
        );
        let variants =
            ["Less", "Equal", "Greater"].map(|name| self.synthetic_variant(variants, name));
        self.synthetic_scope();
        (definition, variants)
    }

    fn iteration_headers(&mut self) -> (ScopeId, IterationHeader) {
        use Kind::{Generic, Lifetime, SelfType};

        use Namespace::Type;

        if let Some(headers) = self.external.iteration {
            return headers;
        }

        let library = self.init_library();
        self.option_header(library);
        let iter = self.synthetic_scope();
        self.synthetic(library, Type, Kind::Module, "iter", Some(iter));
        let (iterator, ()) = self.iteration_trait(iter, "Iterator", "next", |_, _| ());
        let (into_iterator, into_iter) =
            self.iteration_trait(iter, "IntoIterator", "into_iter", |this, members| {
                this.synthetic(members, Type, Kind::Alias, "IntoIter", None)
            });
        let mut implementation = |trait_name, lifetime| {
            let parameters = self.synthetic_scope();
            self.synthetic(parameters, Type, SelfType, "Self", None);
            let parameter = self.synthetic(parameters, Type, Generic, "I", None);
            if lifetime {
                self.synthetic(parameters, Type, Lifetime, "a", None);
            }
            let members = self.synthetic_scope();
            let method = self.iterator_members(members, trait_name);
            (parameter, method)
        };
        let (identity_parameter, identity) = implementation("IntoIterator", false);
        let (reference_parameter, reference_next) = implementation("Iterator", true);
        let header = IterationHeader {
            iterator,
            into_iterator,
            into_iter,
            identity,
            identity_parameter,
            identity_ordinal: self.prelude_declaration_number(identity),
            reference_next,
            reference_parameter,
            reference_ordinal: self.prelude_declaration_number(reference_next),
        };
        self.external.iteration = Some((iter, header));
        (iter, header)
    }

    fn slice_module(&mut self, library: ScopeId) -> ScopeId {
        if let Some(slice) = self.external.slice_module {
            return slice;
        }
        let slice = self.synthetic_scope();
        self.external.slice_module = Some(slice);
        self.synthetic(library, Namespace::Type, Kind::Module, "slice", Some(slice));
        slice
    }

    fn slice_cursor_nominal(&mut self, slice: ScopeId, mutable: bool) -> SliceCursorNominal {
        let index = usize::from(mutable);
        if let Some(nominal) = self.external.slice_nominals[index] {
            return nominal;
        }
        let fields = self.synthetic_scope();
        let name = if mutable { "IterMut" } else { "Iter" };
        let definition = self.synthetic(slice, Namespace::Type, Kind::Struct, name, Some(fields));
        let parameters = self.synthetic_scope();
        self.synthetic(parameters, Namespace::Type, Kind::Lifetime, "a", None);
        let element = self.synthetic(parameters, Namespace::Type, Kind::Generic, "T", None);
        let nominal = SliceCursorNominal {
            definition,
            element,
        };
        self.external.slice_nominals[index] = Some(nominal);
        nominal
    }

    fn slice_iteration_headers(&mut self, library: ScopeId, source: Option<Site>) {
        use Kind::{Function, Generic, Lifetime, SelfType};

        use Namespace::{Type, Value};

        if self.external.slice_headers {
            return;
        }

        self.iteration_headers();
        let slice = self.slice_module(library);
        let records = [false, true].map(|mutable| {
            let nominal = self.slice_cursor_nominal(slice, mutable);
            if mutable {
                let ptr = self.synthetic_scope();
                self.synthetic(library, Type, Kind::Module, "ptr", Some(ptr));
                self.synthetic(ptr, Value, Function, "read", None);
                let parameters = self.synthetic_scope();
                self.synthetic(parameters, Type, Generic, "T", None);
            }
            let [
                (from_slice, from_slice_args),
                (from_array, from_array_args),
                (next, next_args),
            ] = [
                ("IntoIterator", false),
                ("IntoIterator", true),
                ("Iterator", false),
            ]
            .map(|(trait_name, count)| {
                let scope = self.synthetic_scope();
                let subject = self.synthetic(scope, Type, SelfType, "Self", None);
                let result = self.synthetic(scope, Type, Generic, "T", None);
                self.synthetic(scope, Type, Lifetime, "a", None);
                if count {
                    self.synthetic(scope, Type, Generic, "N", None);
                }
                (self.iterator_members(scope, trait_name), [subject, result])
            });
            let scope = self.synthetic_scope();
            self.synthetic(scope, Type, SelfType, "Self", None);
            let inherent_element = self.synthetic(scope, Type, Generic, "T", None);
            let method = if mutable { "iter_mut" } else { "iter" };
            let inherent = self.synthetic(scope, Value, Function, method, None);
            SliceCursorHeader {
                nominal,
                slice: from_slice,
                array: from_array,
                next,
                inherent,
                application: [from_slice_args, from_array_args, next_args],
                inherent_element,
                ordinals: [from_slice, from_array, next, inherent]
                    .map(|def| self.prelude_declaration_number(def)),
            }
        });
        self.external.slice_headers = true;
        if let Some(source) = source {
            self.graph.slice_cursors = Some(Box::new((records, source)));
        }
    }

    fn iteration_trait<T>(
        &mut self,
        module: ScopeId,
        name: &str,
        method: &str,
        extra: impl FnOnce(&mut Self, ScopeId) -> T,
    ) -> (IteratorTrait, T) {
        use Kind::{Alias, BuiltinTrait, Function, Generic};
        use Namespace::{Type, Value};
        let members = self.synthetic_scope();
        let definition = self.synthetic(module, Type, BuiltinTrait, name, Some(members));
        let parameters = self.synthetic_scope();
        let subject = self.synthetic(parameters, Type, Generic, "Self", None);
        let item = self.synthetic(members, Type, Alias, "Item", None);
        let output = extra(self, members);
        let method = self.synthetic(members, Value, Function, method, None);
        (
            IteratorTrait {
                definition,
                subject,
                item,
                method,
            },
            output,
        )
    }

    fn iterator_members(&mut self, scope: ScopeId, trait_name: &str) -> DefId {
        self.synthetic(scope, Namespace::Type, Kind::Alias, "Item", None);
        if trait_name == "Iterator" {
            self.synthetic(scope, Namespace::Value, Kind::Function, "next", None)
        } else {
            self.synthetic(scope, Namespace::Type, Kind::Alias, "IntoIter", None);
            self.synthetic(scope, Namespace::Value, Kind::Function, "into_iter", None)
        }
    }
}
