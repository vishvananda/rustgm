use crate::fasthash::HashMap;
use crate::source::Missing;

use crate::syntax::configuration::NameAttribute;
use crate::syntax::items::{GenericKind, ItemKind, Shape, Visibility};
use crate::syntax::{Children, NodeId, Syntax};

use super::{
    Access, Binding, DefId, Definition, Error, FileId, Graph, Key, Kind, MetadataInputs, ModuleId,
    NameId, Namespace, Origin, ROOT, ROOT_SCOPE, Result, ScopeFlags, ScopeId, Site, Sysroot,
};

#[derive(Clone, Copy)]
pub(super) enum Role {
    Value,
    Type,
    Argument,
    Condition,
    TypePattern,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Collect,
    Resolve,
}

#[derive(Clone, Copy)]
pub(super) enum Work {
    Item(Site, ScopeId, Option<Access>),
    OriginalItem(Site, ScopeId, Option<Access>),
    Node(Site, ScopeId, Role),
    Pattern(Site, ScopeId, Kind),
    Parameters(Site, ScopeId, Children),
    ParameterType(Site, ScopeId, usize),
    EndParameterType(usize),
    InstallPattern(ScopeId, Kind, usize),
    Generics(Site, ScopeId, Children),
    PathArguments(Site, ScopeId),
    Default(Site, NodeId, ScopeId, Role),
    EndDefault(Option<(Site, ScopeId)>),
}

pub(super) const SOURCE_CONST_FEATURE_ERROR: &str =
    "source const traits and bounds require const_trait_impl";

pub(super) struct Resolver {
    pub(super) graph: Graph,
    pub(super) metadata: Option<MetadataInputs>,
    pub(super) primitives: HashMap<NameId, DefId>,
    regions: HashMap<(ModuleId, NodeId), ScopeId>,
    pending_lifetimes: Vec<(Site, ScopeId, NameId)>,
    quantified_binders: Option<Box<HashMap<ScopeId, Site>>>,
    pub(super) work: Vec<Work>,
    pub(super) generated_items: Vec<Work>,
    pub(super) global_assembly: Vec<(Site, ScopeId)>,
    pub(super) phase: Phase,
    pub(super) gate_source_const_traits: bool,
    pub(super) path_scratch: Vec<NameId>,
    pub(super) library_path: Vec<DefId>,
    opaque_type_scratch: Vec<Site>,
    pub(super) empty_groups: Vec<super::imports::EmptyGroup>,
    pub(super) pattern_scratch: super::pattern::PatternBindings,
    pub(super) pending_bindings: Vec<super::pattern::PatternBinding>,
    pub(super) skipped_parameter_bindings: usize,
    pub(super) residual_targets: HashMap<ScopeId, crate::source::Span>,
    pub(super) generic_default: Option<(Site, ScopeId)>,
    pub(super) impl_target_enums: HashMap<DefId, super::resolve::ImplTargetEnum>,
    pub(super) external: super::external::External,
}

impl Resolver {
    pub(super) fn new(graph: Graph) -> Self {
        Self {
            graph,
            metadata: None,
            primitives: HashMap::default(),
            regions: HashMap::default(),
            pending_lifetimes: Vec::new(),
            quantified_binders: None,
            work: Vec::new(),
            generated_items: Vec::new(),
            global_assembly: Vec::new(),
            path_scratch: Vec::new(),
            library_path: Vec::new(),
            opaque_type_scratch: Vec::new(),
            empty_groups: Vec::new(),
            pattern_scratch: super::pattern::PatternBindings::default(),
            pending_bindings: Vec::new(),
            skipped_parameter_bindings: 0,
            residual_targets: HashMap::default(),
            generic_default: None,
            impl_target_enums: HashMap::default(),
            phase: Phase::Collect,
            gate_source_const_traits: false,
            external: super::external::External::default(),
        }
    }

    pub(super) fn run(&mut self, proc_macros: Option<&dyn crate::procedural::Hosts>) -> Result {
        self.graph.check_runtime_attributes()?;
        self.graph.index_coroutine_markers()?;
        self.gate_source_const_traits = !self.graph.requests_feature("const_trait_impl");
        self.module_scope(ROOT);
        if self.graph.expansion.is_some() {
            let name = self.graph.modules.get(ROOT).name;
            let root = self.graph.new_def(Definition {
                name,
                scope: ROOT_SCOPE,
                access: Access::PUBLIC,
                site: None,
                members: Some(ROOT_SCOPE),
                namespace: Namespace::Type,
                kind: Kind::Module,
            });
            self.graph.modules.records[ROOT.index()].definition = Some(root);
            if !(self.graph.source_provider() && self.graph.source_options.inspection.types) {
                for builtin in super::expansion::BUILTINS {
                    let name = self
                        .graph
                        .names
                        .find(builtin)
                        .ok_or(Missing("interned builtin macro"))?;
                    self.graph.new_def(Definition {
                        name,
                        scope: ROOT_SCOPE,
                        access: Access::PUBLIC,
                        site: None,
                        members: None,
                        namespace: Namespace::Macro,
                        kind: Kind::BuiltinMacro,
                    });
                }
            }
            if let Some(name) = self
                .graph
                .expansion
                .as_ref()
                .and_then(|expansion| expansion.test_import)
            {
                self.declare_test_macro(name)?;
            }
        } else {
            self.declare_primitives();
        }
        if let Sysroot::Client(provider) = &self.graph.source_options.sysroot
            && !self
                .metadata
                .as_ref()
                .is_some_and(|metadata| metadata.has_source_provider(provider))
        {
            return Err(Error::new(
                FileId::new(0),
                0,
                "source client provider metadata is missing",
            ));
        }
        if let Some(metadata) = self.metadata.take() {
            if metadata.uses_callable_builtins() {
                self.declare_callable_builtins();
            }
            let markers = metadata.auto_builtins();
            if markers != 0 {
                self.declare_auto_builtins(markers)?;
            }
            if metadata.uses_memory_builtins()
                || metadata.uses_atomic_builtins()
                || metadata.uses_result_builtin()
                || metadata.uses_option_builtin()
            {
                let file = self.graph.modules.get(ROOT).file;
                let node = self.graph.modules.file(file).expanded()?.root;
                let source = Site { file, node };
                if metadata.uses_memory_builtins() {
                    self.declare_memory_builtins(source);
                }
                if metadata.uses_atomic_builtins() {
                    self.declare_atomic_builtins(source, metadata.uses_atomic_storage());
                }
                if metadata.uses_result_builtin() {
                    self.declare_result_builtin(source);
                }
                if metadata.uses_option_builtin() {
                    self.declare_option_builtin(source);
                }
            }
            self.graph
                .install_metadata(metadata)
                .map_err(|message| Error::new(FileId::new(0), 0, message))?;
        }
        if let Some(hosts) = proc_macros {
            self.install_proc_macro_externs(hosts)?;
        }
        let root = self.graph.modules.get(ROOT);
        self.items(root.file, root.items, ROOT_SCOPE, None);
        self.walk()?;
        while !self.generated_items.is_empty() {
            self.work.extend(self.generated_items.drain(..).rev());
            self.walk()?;
        }
        if self.graph.expansion.is_some() {
            if self.graph.source_options.inspection.types
                && self.graph.expansion.as_ref().is_some_and(|expansion| {
                    expansion.test_attribute_used && expansion.test_definition.is_none()
                })
            {
                let name = self.graph.names.intern("test");
                self.declare_test_macro(name)?;
            }
            self.declare_primitives();
            // Binders belong to resolved type syntax. Allocate them after the
            // item and primitive definition prefix and before resolving uses.
            for (site, scope, name) in std::mem::take(&mut self.pending_lifetimes) {
                self.declare_generic(site, scope, name, Namespace::Lifetime)?;
            }
            self.graph.names.publish_remaining();
            self.external.track_option_ordinal = ["Option", "Some", "None", "option"]
                .into_iter()
                .any(|name| self.graph.names.find(name).is_some());
            self.external.track_slice_ordinal =
                self.graph.bootstrap_library() && self.graph.names.find("len").is_some();
        }
        self.graph.validate_no_core()?;
        self.graph.bind_source_roles(&self.regions)?;
        self.solve_imports()?;
        self.phase = Phase::Resolve;
        for i in 0..self.graph.modules.records.len() {
            let module = self.graph.modules.get(ModuleId::new(i));
            // Source loading assigns IDs before an item macro can replace a
            // module. Only the declarations reached by collection have scopes.
            let Some(scope) = module.scope else {
                continue;
            };
            self.items(module.file, module.items, scope, None);
            self.walk()?;
        }
        self.resolve_opaque_definers()?;
        self.finish_external()?;
        self.graph.collect_api_policy()?;
        if self.graph.has_source_sysroot() {
            self.graph.check_api_availability()?;
        }
        self.graph.collect_anonymous_type_inputs(&self.regions);
        self.retain_defining_scopes();
        self.define_global_assembly();
        Ok(())
    }

    fn define_global_assembly(&mut self) {
        let name = self.graph.modules.get(ROOT).name;
        self.graph.global_assembly = self
            .global_assembly
            .drain(..)
            .map(|(site, scope)| {
                // These bodies have no binding and are instantiated as codegen roots.
                let def = self.graph.new_def(Definition {
                    name,
                    scope,
                    access: Access::local(self.graph.scope(scope).module),
                    site: None,
                    members: None,
                    namespace: Namespace::Value,
                    kind: Kind::Function,
                });
                (def, site)
            })
            .collect();
    }

    fn retain_defining_scopes(&mut self) {
        if !self.graph.has_source_sysroot() && self.graph.source_options.identity.is_none() {
            return;
        }
        let graph = &self.graph;
        let mut needed = crate::fasthash::HashSet::default();
        for (_, def) in graph.definitions.locals() {
            if def.site.is_none() || !super::metadata::defining_paths::named_definition(def.kind) {
                continue;
            }
            let mut scope = def.scope;
            while let Some(parent) = graph.scope(scope).parent {
                if !needed.insert(scope) {
                    break;
                }
                scope = parent;
            }
        }
        if needed.is_empty() {
            return;
        }
        let selected = graph
            .definitions
            .locals()
            .filter_map(|(index, def)| {
                if !matches!(
                    def.kind,
                    Kind::Function | Kind::Trait | Kind::Const | Kind::Static | Kind::Enum
                ) {
                    return None;
                }
                let site = def.site?;
                let scope = *self
                    .regions
                    .get(&(graph.scope(def.scope).module, site.node))?;
                needed.contains(&scope).then(|| (scope, DefId::new(index)))
            })
            .collect::<HashMap<_, _>>();
        if !selected.is_empty() {
            self.graph.defining_scopes = Some(Box::new(selected));
        }
    }

    fn declare_test_macro(&mut self, name: NameId) -> Result {
        let def = self.graph.new_def(Definition {
            name,
            scope: ROOT_SCOPE,
            access: Access::PUBLIC,
            site: None,
            members: None,
            namespace: Namespace::Macro,
            kind: Kind::BuiltinMacro,
        });
        self.graph
            .expansion
            .as_mut()
            .ok_or(Missing("test macro expansion state"))?
            .test_definition = Some(def);
        Ok(())
    }

    fn declare_primitives(&mut self) {
        let base = self.graph.ensure_primitives();
        for ordinal in 0..super::types::METADATA_PRIMITIVES {
            let id = DefId::new(base.index() + ordinal);
            self.primitives.insert(self.graph.def(id).name, id);
        }
    }

    fn walk(&mut self) -> Result {
        while let Some(task) = self.work.pop() {
            match task {
                Work::Item(site, scope, access) => self.item(site, scope, access)?,
                Work::OriginalItem(site, scope, access) => {
                    self.item_declaration(site, scope, access)?;
                }
                Work::Node(site, scope, role) => self.node(site, scope, role)?,
                Work::Pattern(site, scope, kind) => self.pattern(site, scope, kind)?,
                Work::Parameters(site, scope, list) => self.parameters(site, scope, list)?,
                Work::ParameterType(site, scope, prefix) => {
                    self.work
                        .push(Work::EndParameterType(self.skipped_parameter_bindings));
                    self.skipped_parameter_bindings = self.pending_bindings.len() - prefix;
                    self.node(site, scope, Role::Type)?;
                }
                Work::EndParameterType(previous) => self.skipped_parameter_bindings = previous,
                Work::InstallPattern(scope, kind, start) => {
                    self.install_pattern(scope, kind, start)?;
                }
                Work::Generics(site, scope, list) => self.generics(site, scope, list)?,
                Work::PathArguments(site, scope) => self.path_arguments(site, scope),
                Work::Default(site, node, scope, role) => {
                    let outer = self.generic_default.replace((site, scope));
                    self.work.push(Work::EndDefault(outer));
                    self.push(site.file, node, scope, role);
                }
                Work::EndDefault(outer) => self.generic_default = outer,
            }
        }
        Ok(())
    }

    pub(super) fn push(&mut self, file: FileId, node: NodeId, scope: ScopeId, role: Role) {
        self.work.push(Work::Node(Site { file, node }, scope, role));
    }

    pub(super) fn optional(
        &mut self,
        file: FileId,
        node: Option<NodeId>,
        scope: ScopeId,
        role: Role,
    ) {
        if let Some(node) = node {
            self.push(file, node, scope, role);
        }
    }

    pub(super) fn nodes(&mut self, file: FileId, list: Children, scope: ScopeId, role: Role) {
        for node in self.graph.modules.file(file).arena.children(list).rev() {
            self.work.push(Work::Node(Site { file, node }, scope, role));
        }
    }

    fn items(&mut self, file: FileId, list: Children, scope: ScopeId, access: Option<Access>) {
        for node in self.graph.modules.file(file).arena.children(list).rev() {
            self.work
                .push(Work::Item(Site { file, node }, scope, access));
        }
    }

    fn module_scope(&mut self, module: ModuleId) -> ScopeId {
        let scope = self.graph.new_scope(module, None, ScopeFlags::BARRIER);
        self.graph.modules.records[module.index()].scope = Some(scope);
        scope
    }

    pub(super) fn region(&mut self, site: Site, parent: ScopeId, flags: ScopeFlags) -> ScopeId {
        let module = self.graph.scope(parent).module;
        match self.phase {
            Phase::Collect => {
                let scope = self.graph.new_scope(module, Some(parent), flags);
                self.regions.insert((module, site.node), scope);
                if flags.has(ScopeFlags::QUANTIFIED) {
                    self.quantified_binders
                        .get_or_insert_with(Box::default)
                        .insert(scope, site);
                }
                scope
            }
            Phase::Resolve => self.regions[&(module, site.node)],
        }
    }

    fn item(&mut self, site: Site, owner: ScopeId, inherited: Option<Access>) -> Result {
        let Some(site) = self.graph.unwrapped(site) else {
            return Ok(());
        };
        if let Some(items) = self
            .graph
            .expansion
            .as_ref()
            .and_then(|expanded| expanded.derived_items.get(&site))
        {
            self.work.push(Work::OriginalItem(site, owner, inherited));
            self.work.extend(
                items
                    .iter()
                    .rev()
                    .map(|&node| Work::Item(Site { node, ..site }, owner, inherited)),
            );
            return Ok(());
        }
        self.item_declaration(site, owner, inherited)
    }

    /// Whether an item needs a definition depends on the owner it finally
    /// lands in, which for an `item` fragment is known only after expansion.
    /// rustc checks this after configuration, so a disabled item is exempt.
    fn definition_fits(&self, site: Site, owner: ScopeId, kind: &ItemKind) -> Result {
        let defined = match kind {
            ItemKind::Function { body, .. } => body.is_some(),
            ItemKind::Const(_, value) | ItemKind::Static { value, .. } => value.is_some(),
            ItemKind::TypeAlias(_, ty) => ty.is_some(),
            _ => return Ok(()),
        };
        let flags = self.graph.scope(owner).flags;
        if flags.has(ScopeFlags::EXTERN) {
            if defined {
                return Err(self
                    .graph
                    .error(site, "external item cannot have a definition"));
            }
        } else if !defined {
            // A trait item may omit its definition, and so may a free
            // intrinsic that the compiler supplies.
            let optional = flags.has(ScopeFlags::TRAIT_BODY)
                || matches!(kind, ItemKind::Function { .. })
                    && !flags.has(ScopeFlags::ASSOCIATED)
                    && self.source_intrinsic(site);
            if !optional {
                return Err(self.graph.error(site, "item requires a definition"));
            }
        }
        Ok(())
    }

    fn source_intrinsic(&self, site: Site) -> bool {
        let file = self.graph.modules.file(site.file);
        file.configuration
            .name_attributes
            .iter()
            .any(|&(owner, attribute)| {
                matches!(attribute, NameAttribute::SourceIntrinsic)
                    && file.unwrap(owner) == Some(site.node)
            })
    }

    fn item_declaration(
        &mut self,
        site: Site,
        owner: ScopeId,
        inherited: Option<Access>,
    ) -> Result {
        let Syntax::Item(id, modifier) = self.graph.syntax(site) else {
            unreachable!()
        };
        let file = self.graph.modules.file(site.file);
        let item = &file.arena.items.records[id.0 as usize];
        if self.gate_source_const_traits
            && matches!(
                item.kind,
                ItemKind::Trait { constant: true, .. } | ItemKind::Impl { constant: true, .. }
            )
            && !self.graph.const_trait_permission(site)
        {
            return Err(self.graph.error(site, SOURCE_CONST_FEATURE_ERROR));
        }
        let collecting = self.phase == Phase::Collect;
        if collecting {
            self.definition_fits(site, owner, &item.kind)?;
        }
        let (visibility, generics, where_clause, name) =
            (item.visibility, item.generics, item.where_clause, item.name);
        let module = self.graph.scope(owner).module;
        let modifier = modifier.map(|id| file.arena.items.modifiers[id.0.get() as usize - 1]);
        let modern_macro = matches!(item.kind, ItemKind::MacroDeclaration(..));
        let expanded_export = self.graph.expansion.as_ref().is_some_and(|expansion| {
            expansion
                .macro_attributes(site)
                .is_some_and(|attrs| attrs.exported)
        });
        let imported_macro = match item.kind {
            ItemKind::MacroRules(_) => self.graph.expansion.as_ref().and_then(|expansion| {
                let record = self.graph.modules.get(module);
                let declaration = record.declaration?;
                expansion
                    .macro_attributes(declaration)
                    .filter(|attrs| attrs.macro_use)?;
                record.parent
            }),
            _ => None,
        };
        let access = if expanded_export {
            Access::PUBLIC
        } else if let Some(parent) = imported_macro {
            Access::local(parent)
        } else if collecting {
            match inherited {
                Some(access) => access,
                None => self.visibility(site.file, visibility, module)?,
            }
        } else {
            inherited.unwrap_or(Access::local(module))
        };
        let barrier = ScopeFlags::BARRIER;
        let scope_flags = match item.kind {
            ItemKind::Function { .. } | ItemKind::Const(..) | ItemKind::TypeAlias(..)
                if self.graph.scope(owner).flags.has(ScopeFlags::ASSOCIATED) =>
            {
                barrier.with(ScopeFlags::INHERIT_GENERICS)
            }
            ItemKind::Trait { .. } => barrier
                .with(ScopeFlags::ASSOCIATED)
                .with(ScopeFlags::TRAIT_BODY),
            ItemKind::Impl { .. } => barrier.with(ScopeFlags::ASSOCIATED),
            ItemKind::Enum(..) => barrier.with(ScopeFlags::VARIANTS),
            ItemKind::ExternBlock(..) => barrier.with(ScopeFlags::EXTERN),
            _ => barrier,
        };
        let (kind, namespace, region, members) = match item.kind {
            ItemKind::Function { .. } => (Some(Kind::Function), Namespace::Value, true, false),
            ItemKind::Struct(..) | ItemKind::Union(..) => {
                (Some(Kind::Struct), Namespace::Type, true, true)
            }
            ItemKind::Enum(..) => (Some(Kind::Enum), Namespace::Type, true, true),
            ItemKind::Trait { .. } => (Some(Kind::Trait), Namespace::Type, true, true),
            ItemKind::TraitAlias(_) => (Some(Kind::TraitAlias), Namespace::Type, true, false),
            ItemKind::Impl { .. } | ItemKind::ExternBlock(..) => {
                (None, Namespace::Type, true, false)
            }
            ItemKind::Const(..) => (Some(Kind::Const), Namespace::Value, true, false),
            ItemKind::Static { .. } => (Some(Kind::Static), Namespace::Value, true, false),
            ItemKind::TypeAlias(..) => (Some(Kind::Alias), Namespace::Type, true, false),
            ItemKind::ForeignType(..) => (Some(Kind::ForeignType), Namespace::Type, false, false),
            ItemKind::MacroRules(..) | ItemKind::MacroDeclaration(..) => {
                (Some(Kind::Macro), Namespace::Macro, false, false)
            }
            ItemKind::Module(..) => {
                if collecting {
                    let child = *self
                        .graph
                        .modules
                        .children
                        .get(&(module, site.node))
                        .ok_or(Missing("child module"))?;
                    let scope = self.module_scope(child);
                    let record = self.graph.modules.get(child);
                    let name = record.name;
                    let definition = self.item_definition(
                        record.declaration.ok_or(Missing("module declaration"))?,
                        owner,
                        access,
                        Kind::Module,
                        Namespace::Type,
                        name,
                        Some(scope),
                        true,
                    )?;
                    self.graph.modules.records[child.index()].definition = Some(definition);
                    let child = self.graph.modules.get(child);
                    self.items(child.file, child.items, scope, None);
                }
                return Ok(());
            }
            ItemKind::Use(tree) => {
                if collecting
                    && self.graph.expansion.as_ref().is_none_or(|expanded| {
                        expanded
                            .source_prelude
                            .is_none_or(|(prelude, _)| prelude != site)
                            && !expanded.superseded_preludes.contains(&site)
                    })
                {
                    self.collect_imports(site.file, tree, owner, access)?;
                }
                return Ok(());
            }
            ItemKind::MacroInvocation(node) => {
                if let Syntax::Expansion(items, _) = file.arena.node(node).kind {
                    if collecting {
                        for node in file.arena.children(items) {
                            self.generated_items.push(Work::Item(
                                Site { node, ..site },
                                owner,
                                inherited,
                            ));
                        }
                    } else {
                        self.items(site.file, items, owner, inherited);
                    }
                } else {
                    self.push(site.file, node, owner, Role::Value);
                }
                return Ok(());
            }
            ItemKind::ExternCrate(alias) => {
                if collecting {
                    self.extern_crate(
                        site,
                        owner,
                        access,
                        name.ok_or(Missing("extern crate name"))?,
                        alias,
                    )?;
                }
                return Ok(());
            }
        };

        let scope = if region {
            self.region(site, owner, scope_flags)
        } else {
            owner
        };
        if collecting {
            if self.graph.scope(scope).flags.has(ScopeFlags::EXTERN) && kind.is_none() {
                self.graph.extern_blocks.push((scope, site));
            }
            let def = if let Some(kind) = kind {
                let name = self.graph.names.intern(name.map_or("_", |span| {
                    self.graph.modules.file(site.file).source.spelling(span)
                }));
                let unnamed = kind == Kind::Const && self.graph.names.get(name) == "_";
                if unnamed && self.graph.scope(owner).flags.has(ScopeFlags::ASSOCIATED) {
                    return Err(self
                        .graph
                        .error(site, "associated constants require a name"));
                }
                let def = self.item_definition(
                    site,
                    owner,
                    access,
                    kind,
                    namespace,
                    name,
                    members.then_some(scope),
                    !unnamed
                        && (kind != Kind::Macro || self.graph.expansion.is_none() || modern_macro),
                )?;
                if kind == Kind::ForeignType {
                    self.graph.foreign_types.push(def);
                }
                self.graph.collect_item_modifier(def, site, modifier)?;
                if kind == Kind::Macro
                    && let Some(expansion) = &mut self.graph.expansion
                {
                    expansion.record_macro_def(site, def);
                }
                if expanded_export {
                    self.graph.put_binding(
                        Key {
                            context: 0,
                            scope: ROOT_SCOPE,
                            name,
                            namespace,
                        },
                        Some(Binding {
                            def,
                            access,
                            ambiguous: false,
                            origin: Origin::Direct,
                        }),
                    );
                }
                Some(def)
            } else {
                None
            };
            if let Some(def) = def.filter(|_| matches!(kind, Some(Kind::Struct | Kind::Enum))) {
                self.graph.scopes[scope.index()].nominal_self = Some(def);
            }
            if matches!(kind, Some(Kind::Trait | Kind::TraitAlias))
                || self.graph.scope(scope).flags.has(ScopeFlags::ASSOCIATED) && kind.is_none()
            {
                let name = self.graph.names.intern("Self");
                self.item_definition(
                    site,
                    scope,
                    Access::local(module),
                    Kind::SelfType,
                    Namespace::Type,
                    name,
                    (kind != Some(Kind::TraitAlias)).then_some(scope),
                    true,
                )?;
            }
            let item = &self.graph.modules.file(site.file).arena.items.records[id.0 as usize];
            if let ItemKind::Struct(shape, fields) = item.kind
                && !matches!(shape, Shape::Record)
            {
                let def = def.ok_or(Missing("struct definition"))?;
                self.declare_constructor(site, owner, def, access, fields)?;
            }
            self.declare_generics(site.file, generics, scope)?;
            let item = &self.graph.modules.file(site.file).arena.items.records[id.0 as usize];
            if let ItemKind::Enum(variants) = item.kind {
                let count = self
                    .graph
                    .modules
                    .file(site.file)
                    .arena
                    .children(variants)
                    .len();
                for index in 0..count {
                    let node = self
                        .graph
                        .modules
                        .file(site.file)
                        .arena
                        .child_at(variants, index)
                        .ok_or(Missing("enum variant"))?;
                    self.declare_variant(
                        Site {
                            file: site.file,
                            node,
                        },
                        scope,
                        access,
                    )?;
                }
            }
        }

        let file = site.file;
        let item = &self.graph.modules.file(file).arena.items.records[id.0 as usize];
        match item.kind {
            ItemKind::Function {
                parameters,
                result,
                body,
                ref qualifiers,
            } => {
                self.graph.syntax_features.async_signatures |= qualifiers.asynchronous;
                let opaque_result = !collecting
                    && self.graph.syntax_features.impl_traits
                    && result.is_some_and(|node| self.has_opaque_type(Site { file, node }));
                self.optional(file, body, scope, Role::Value);
                // Resolve published opaque bounds after allocating the input
                // bindings. Prelude lookups in the bounds can introduce defs.
                if opaque_result {
                    self.optional(file, result, scope, Role::Type);
                }
                self.schedule_pattern_install(scope, Kind::Parameter);
                if !opaque_result {
                    self.optional(file, result, scope, Role::Type);
                }
                self.work.push(Work::Parameters(site, scope, parameters));
                // Resolve generic constraints before input bindings contribute
                // to the declaration prefix for library items.
                self.nodes(file, where_clause, scope, Role::Type);
                self.work.push(Work::Generics(site, scope, generics));
            }
            ItemKind::Struct(_, fields) | ItemKind::Union(fields) | ItemKind::Enum(fields) => {
                self.nodes(file, fields, scope, Role::Type);
                self.nodes(file, where_clause, scope, Role::Type);
                self.work.push(Work::Generics(site, scope, generics));
            }
            ItemKind::Trait { bounds, items, .. } => {
                self.items(file, items, scope, Some(access));
                self.nodes(file, where_clause, scope, Role::Type);
                self.nodes(file, bounds, scope, Role::Type);
                self.work.push(Work::Generics(site, scope, generics));
            }
            ItemKind::TraitAlias(bounds) => {
                self.nodes(file, where_clause, scope, Role::Type);
                self.nodes(file, bounds, scope, Role::Type);
                self.work.push(Work::Generics(site, scope, generics));
            }
            ItemKind::Impl {
                trait_path,
                target,
                items,
                ..
            } => {
                self.items(file, items, scope, None);
                self.nodes(file, where_clause, scope, Role::Type);
                self.push(file, target, scope, Role::Type);
                self.optional(file, trait_path, scope, Role::Type);
                self.work.push(Work::Generics(site, scope, generics));
            }
            ItemKind::Const(ty, value) | ItemKind::Static { ty, value, .. } => {
                self.optional(file, value, scope, Role::Value);
                self.push(file, ty, scope, Role::Type);
            }
            ItemKind::TypeAlias(bounds, value) => {
                self.optional(file, value, scope, Role::Type);
                self.nodes(file, where_clause, scope, Role::Type);
                self.nodes(file, bounds, scope, Role::Type);
                self.work.push(Work::Generics(site, scope, generics));
            }
            ItemKind::ExternBlock(_, _, items) => self.items(file, items, scope, None),
            ItemKind::MacroRules(_) | ItemKind::MacroDeclaration(..) if !collecting => {
                self.graph.mark_macro_definition(site, scope);
            }
            ItemKind::ForeignType(_) | ItemKind::MacroRules(_) | ItemKind::MacroDeclaration(..) => {
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "fields of a sourced definition and its binding policy"
    )]
    pub(super) fn item_definition(
        &mut self,
        site: Site,
        scope: ScopeId,
        access: Access,
        kind: Kind,
        namespace: Namespace,
        name: NameId,
        members: Option<ScopeId>,
        bind: bool,
    ) -> Result<DefId> {
        let offset = self.graph.modules.file(site.file).span(site.node).start;
        let def = self.graph.define(
            Definition {
                name,
                scope,
                access,
                site: Some(site),
                members,
                namespace,
                kind,
            },
            offset,
            bind,
            kind == Kind::Macro,
        )?;
        if matches!(
            kind,
            Kind::Struct | Kind::Enum | Kind::Constructor | Kind::Variant
        ) {
            self.graph.aggregate_definitions.push(def);
        } else if matches!(kind, Kind::Trait | Kind::SelfType) {
            self.graph.register_const_owner(def, site, kind);
        }
        Ok(def)
    }

    // A tuple constructor cannot expose a field outside its declared visibility.
    fn declare_constructor(
        &mut self,
        site: Site,
        owner: ScopeId,
        def: DefId,
        mut access: Access,
        fields: Children,
    ) -> Result {
        let module = self.graph.scope(owner).module;
        let file = self.graph.modules.file(site.file);
        for node in file.arena.children(fields) {
            let Some(field) = file.unwrap(node) else {
                continue;
            };
            let (_, visibility, _) = file
                .arena
                .node(field)
                .kind
                .field()
                .ok_or(Missing("tuple field declaration"))?;
            let field_access = self.visibility(site.file, visibility, module)?;
            access = self.graph.narrower_access(access, field_access);
        }
        self.item_definition(
            site,
            owner,
            access,
            Kind::Constructor,
            Namespace::Value,
            self.graph.def(def).name,
            None,
            true,
        )?;
        Ok(())
    }

    fn declare_variant(&mut self, site: Site, scope: ScopeId, access: Access) -> Result {
        let Some(site) = self.graph.unwrapped(site) else {
            return Ok(());
        };
        let Syntax::Variant(id) = self.graph.syntax(site) else {
            unreachable!()
        };
        let file = self.graph.modules.file(site.file);
        let variant = &file.arena.items.variants[id as usize];
        let shape = variant.shape;
        let name = self.graph.names.intern(file.source.spelling(variant.name));
        self.item_definition(
            site,
            scope,
            access,
            Kind::Variant,
            Namespace::Type,
            name,
            None,
            true,
        )?;
        if !matches!(shape, Shape::Record) {
            self.item_definition(
                site,
                scope,
                access,
                Kind::Variant,
                Namespace::Value,
                name,
                None,
                true,
            )?;
        }
        Ok(())
    }

    pub(super) fn declare_generics(
        &mut self,
        file: FileId,
        list: Children,
        scope: ScopeId,
    ) -> Result {
        let len = self.graph.modules.file(file).arena.children(list).len();
        for index in 0..len {
            let node = self
                .graph
                .modules
                .file(file)
                .arena
                .child_at(list, index)
                .ok_or(Missing("generic parameter"))?;
            let Some(site) = self.graph.unwrapped(Site { file, node }) else {
                continue;
            };
            let Syntax::Generic(id) = self.graph.syntax(site) else {
                unreachable!()
            };
            let file = self.graph.modules.file(file);
            let generic = &file.arena.items.generics[id as usize];
            let namespace = match generic.kind {
                GenericKind::Type => Namespace::Type,
                GenericKind::Const => Namespace::Value,
                GenericKind::Lifetime => Namespace::Lifetime,
            };
            let name = self.graph.names.intern(file.source.spelling(generic.name));
            if namespace == Namespace::Lifetime
                && matches!(self.graph.names.get(name), "static" | "_")
            {
                return Err(self.graph.error(site, "reserved lifetime parameter name"));
            }
            if namespace == Namespace::Lifetime && self.graph.expansion.is_some() {
                self.pending_lifetimes.push((site, scope, name));
            } else {
                self.declare_generic(site, scope, name, namespace)?;
            }
        }
        Ok(())
    }

    fn declare_generic(
        &mut self,
        site: Site,
        scope: ScopeId,
        name: NameId,
        namespace: Namespace,
    ) -> Result {
        self.check_generic_shadowing(site, scope, name, namespace)?;
        self.item_definition(
            site,
            scope,
            Access::local(self.graph.scope(scope).module),
            Kind::Generic,
            namespace,
            name,
            None,
            true,
        )?;
        Ok(())
    }

    fn check_generic_shadowing(
        &self,
        site: Site,
        scope: ScopeId,
        name: NameId,
        namespace: Namespace,
    ) -> Result {
        let other = match namespace {
            Namespace::Type => Some(Namespace::Value),
            Namespace::Value => Some(Namespace::Type),
            _ => None,
        };
        let context = self.graph.item_binding_context(site);
        let mut current = scope;
        loop {
            let has_generic = |namespace| {
                let key = Key {
                    context,
                    scope: current,
                    name,
                    namespace,
                };
                self.graph
                    .displaced_parameter(key)
                    .or_else(|| self.graph.binding(key))
                    .is_some_and(|binding| self.graph.def(binding.def).kind == Kind::Generic)
            };
            // The ordinary declaration check diagnoses same-namespace
            // duplicates in the current scope.
            if current == scope && other.is_some_and(has_generic) && self.graph.expansion.is_some()
            {
                return Err(self.graph.error(site, "duplicate generic parameter"));
            }
            if (current != scope && has_generic(namespace)) || other.is_some_and(has_generic) {
                if namespace == Namespace::Lifetime
                    && let Some(&binder) = self
                        .quantified_binders
                        .as_ref()
                        .and_then(|binders| binders.get(&scope))
                {
                    return Err(self
                        .graph
                        .error(binder, "quantified lifetime shadows an enclosing lifetime"));
                }
                return Err(self.graph.error(
                    site,
                    format!(
                        "generic parameter `{}` is already in scope",
                        self.graph.names.get(name)
                    ),
                ));
            }
            let region = self.graph.scope(current);
            if region.flags.has(ScopeFlags::BARRIER)
                && !region.flags.has(ScopeFlags::INHERIT_GENERICS)
            {
                break;
            }
            let Some(parent) = region.parent else { break };
            current = parent;
        }
        Ok(())
    }

    fn visibility(&self, file: FileId, visibility: Visibility, module: ModuleId) -> Result<Access> {
        self.graph.field_visibility(file, visibility, module)
    }
}

impl Graph {
    pub(super) fn field_visibility(
        &self,
        file: FileId,
        visibility: Visibility,
        module: ModuleId,
    ) -> Result<Access> {
        let site = match visibility {
            Visibility::Private => return Ok(Access::local(module)),
            Visibility::Public => return Ok(Access::PUBLIC),
            Visibility::Restricted(node) => Site { file, node },
        };
        let file = self.modules.file(file);
        let (absolute, parts) = match file.arena.node(site.node).kind {
            Syntax::Path(absolute, parts) => (absolute, Some(parts)),
            _ => (false, None),
        };
        let mut names = parts
            .into_iter()
            .flat_map(|parts| file.arena.children(parts))
            .chain(parts.is_none().then_some(site.node))
            .map(|id| self.names.get(file.name(id)))
            .peekable();
        let wrong = || self.error(site, "visibility must name an ancestor module");
        let keyword = names
            .peek()
            .is_some_and(|name| matches!(*name, "crate" | "self" | "super" | "$crate"));
        let mut base = if keyword && !absolute {
            match names.next() {
                Some("crate") => ROOT,
                Some("self") => module,
                Some("super") => self.modules.get(module).parent.ok_or_else(wrong)?,
                _ => return Err(wrong()),
            }
        } else if !keyword && self.edition() == crate::edition::Edition::E2015 {
            // Before 2018 a restriction path is crate-relative, with or
            // without its leading `::`. Later editions only accept paths
            // starting with `crate`, `self` or `super`.
            ROOT
        } else {
            return Err(wrong());
        };
        while names.next_if_eq(&"super").is_some() {
            base = self.modules.get(base).parent.ok_or_else(wrong)?;
        }
        let names = names.collect::<Vec<_>>();
        let depth = self.modules.get(base).depth;
        let distance = u32::try_from(names.len()).map_err(|_| wrong())?;
        let target_depth = depth.checked_add(distance).ok_or_else(wrong)?;
        let mut target = module;
        if self.modules.get(target).depth < target_depth {
            return Err(wrong());
        }
        while self.modules.get(target).depth > target_depth {
            target = self
                .modules
                .get(target)
                .parent
                .ok_or(Missing("ancestor module"))?;
        }
        let mut check = target;
        for name in names.into_iter().rev() {
            let record = self.modules.get(check);
            if self.names.get(record.name) != name {
                return Err(wrong());
            }
            check = record.parent.ok_or(Missing("ancestor module"))?;
        }
        if check == base {
            Ok(Access::local(target))
        } else {
            Err(wrong())
        }
    }
}

impl Resolver {
    fn has_opaque_type(&mut self, site: Site) -> bool {
        let work = &mut self.opaque_type_scratch;
        work.push(site);
        let found = self.graph.next_opaque_type(work).is_some();
        work.clear();
        found
    }
}

impl Graph {
    pub(super) fn next_opaque_type(&self, work: &mut Vec<Site>) -> Option<Site> {
        use crate::syntax::TypeFlavor;
        while let Some(ty) = work.pop() {
            let file = self.modules.file(ty.file);
            if !file.configuration.is_active(ty.node) {
                continue;
            }
            let child = |node| Site {
                file: ty.file,
                node,
            };
            match self.syntax(ty) {
                Syntax::TraitType(true, _) => return Some(ty),
                Syntax::Group(inner)
                | Syntax::Expansion(_, Some(inner))
                | Syntax::Attributed(_, _, inner) => work.push(child(inner)),
                Syntax::Type(TypeFlavor::Array | TypeFlavor::Pattern, children) => {
                    work.extend(file.arena.children(children).take(1).map(child));
                }
                Syntax::Type(_, children)
                | Syntax::Path(_, children)
                | Syntax::Applied(_, children, None, false) => {
                    work.extend(file.arena.children(children).rev().map(child));
                }
                _ => {}
            }
        }
        None
    }
}
