//! Early macro paths reuse the ordinary import dependency graph and glob journals.
use super::{
    Builtin, Call, Error, MacroTarget, ModuleId, NodeId, NodeKey, Package, bindings::Bindings,
};
use crate::expand::marks::ItemContext;
use crate::support::hash::{HashMap, HashSet};
use crate::{
    expand::{
        marks::ExpansionId,
        textual::{self, Observer, Scope as TextScope, Scopes},
    },
    resolve::{
        imports::{TextualSource, Work},
        index::{Context, Pending, State},
        lookup::{BindingKey, Lookup, LookupMode, Observations},
        model::{Access, Binding, DefId, DefKind, Definition, Namespace, Origin, ScopeId},
    },
    support::names::NameId,
    syntax::item::Visibility,
};
use std::collections::VecDeque;

pub(super) struct Paths {
    pub state: State,
    work: Work,
    macros: Vec<Option<DefId>>,
    macro_targets: HashMap<DefId, MacroTarget>,
    textual: Vec<Option<(TextScope, ExpansionId)>>,
    text_ready: VecDeque<usize>,
    text_queued: Vec<bool>,
    waiting: HashMap<BindingKey, HashSet<usize>>,
    pending: Vec<Pending>,
}
#[derive(Clone, Copy)]
struct Publication {
    context: Context,
    node: NodeId,
    introduction: ExpansionId,
    definitions: usize,
    scopes: usize,
}
impl Paths {
    pub(super) fn reserve_staged_names(
        &mut self,
        package: &mut Package,
        work: &mut crate::resolve::crates::ReservationWork,
    ) -> Result<Option<crate::resolve::crates::ReservationSeed>, Error> {
        let seed = crate::resolve::crates::reserve_names(&mut self.state.bind(package), work)?;
        if seed.is_some() {
            // This is still before the first scan/import observation, matching
            // ordinary Paths::new's ordering after import_crates completes.
            self.work = Work::new(&self.state.facts, package.admitted_source_bytes());
            self.work.observe();
        }
        Ok(seed)
    }
    /// Grant the import-lineage ledger every source admitted so far, before
    /// the new source's imports are read.
    pub(super) fn admit(&mut self, admitted: usize) {
        self.work.lineage_budget.admit(admitted);
    }
    pub fn invocation(
        &mut self,
        expansion: ExpansionId,
        parent: ExpansionId,
        (index, definition): (usize, &super::Definition),
    ) -> Result<(), &'static str> {
        let scope = definition
            .site_scope(index, &self.state.facts)
            .ok_or("missing macro definition scope")?;
        self.state
            .facts
            .introductions
            .invocation(expansion, parent, scope, definition.node)
    }

    /// Bind an executing local builtin to its actual canonical source item.
    pub(super) fn checked_source_macro(
        &self,
        index: usize,
        entry: &super::Definition,
    ) -> Result<NodeKey, &'static str> {
        let id = self
            .macros
            .get(index)
            .copied()
            .flatten()
            .ok_or("source builtin has no canonical macro index")?;
        let actual = self
            .state
            .facts
            .definitions
            .get(id.0 as usize)
            .ok_or("missing canonical macro definition")?;
        let scope = self
            .state
            .facts
            .scopes
            .get(actual.scope.0 as usize)
            .ok_or("missing canonical macro scope")?;
        if actual.kind != DefKind::Macro
            || actual.namespace != Namespace::Macro
            || actual.name != entry.name
            || actual.node != entry.node
            || scope.module != entry.module
        {
            return Err("source builtin canonical owner changed");
        }
        let node = actual
            .node
            .ok_or("source builtin has no declaration node")?;
        if self.state.facts.node_scopes.get(&(entry.module, node.node)) != Some(&actual.scope) {
            return Err("source builtin definition scope changed");
        }
        Ok(node)
    }

    pub fn new(
        package: &mut Package,
        dependencies: Option<std::sync::Arc<crate::support::crates::Dependencies>>,
    ) -> Result<Self, Error> {
        let mut state = State::default();
        let scope = state.bind(package).new_scope(None, ModuleId(0), true)?;
        state.facts.module_scopes.push(scope);
        state.facts.crate_root = Some(DefId(0));
        state.facts.definitions.push(Definition {
            name: package.modules[0].name,
            namespace: Namespace::Type,
            kind: DefKind::Module,
            scope,
            node: None,
            access: Access::Public,
            members: Some(scope),
        });
        let mut macro_targets = HashMap::default();
        let bootstrap = !package.uses_source_bindings();
        for builtin in Builtin::BOOTSTRAP
            .into_iter()
            .filter(|builtin| bootstrap && builtin.context_free())
        {
            let name = package
                .names
                .intern(builtin.name())
                .map_err(|e| Error::at(super::FileId(0), 0, e))?;
            let target = DefId(
                u32::try_from(state.facts.definitions.len())
                    .map_err(|_| Error::at(super::FileId(0), 0, "too many builtin definitions"))?,
            );
            state.facts.definitions.push(Definition {
                name,
                namespace: Namespace::Macro,
                kind: DefKind::BuiltinMacro,
                scope,
                node: None,
                access: Access::Public,
                members: None,
            });
            state.facts.macro_prelude.insert(name, target);
            macro_targets.insert(target, MacroTarget::Builtin(builtin));
        }
        if let Some(dependencies) = dependencies {
            state.bind(package).import_crates(dependencies)?;
            state.bind(package).inject_core()?;
        }
        let mut work = Work::new(&state.facts, package.admitted_source_bytes());
        work.observe();
        Ok(Self {
            state,
            work,
            macros: Vec::new(),
            macro_targets,
            textual: Vec::new(),
            text_ready: VecDeque::new(),
            text_queued: Vec::new(),
            waiting: HashMap::default(),
            pending: Vec::new(),
        })
    }
    pub fn item(
        &mut self,
        package: &mut Package,
        context: Context,
        node: NodeId,
        item: crate::syntax::item::Item,
        introduction: ExpansionId,
    ) -> Result<ScopeId, Error> {
        let mut resolver = self.state.bind(package);
        let publication = Publication {
            context,
            node,
            introduction,
            definitions: resolver.facts.definitions.len(),
            scopes: resolver.facts.scopes.len(),
        };
        let access = resolver.visibility(context, item.visibility)?;
        let body = resolver.declare_item(context, node, item, access)?;
        Self::publish_item(&mut resolver, &mut self.work, publication)?;
        // Unnameable `impl Trait` parameters have no binding to publish.
        if matches!(item.kind, crate::syntax::item::ItemKind::Function { .. }) {
            self.pending.push(Pending::Anonymous(body, node, item));
        }
        Ok(body.scope)
    }
    pub fn scoped_item(
        &mut self,
        package: &mut Package,
        context: Context,
        node: NodeId,
        owner: Option<NodeId>,
        item: crate::syntax::item::Item,
        introduced: (usize, ExpansionId),
    ) -> Result<
        (
            crate::resolve::index::unavailable_macros::ScopedDeclaration,
            NameId,
        ),
        Error,
    > {
        let (index, introduction) = introduced;
        let mut resolver = self.state.bind(package);
        let publication = Publication {
            context,
            node,
            introduction,
            definitions: resolver.facts.definitions.len(),
            scopes: resolver.facts.scopes.len(),
        };
        let access = resolver.visibility(context, item.visibility)?;
        let (_, mode) = resolver.declare_scoped(context, node, item, access, owner)?;
        Self::publish_item(&mut resolver, &mut self.work, publication)?;
        let id = *resolver
            .facts
            .item_definitions
            .get(&(context.module, node, Namespace::Macro))
            .ok_or_else(|| {
                resolver.error(
                    context,
                    node,
                    "scoped declaration has no actual item identity",
                )
            })?;
        let role = mode
            .header
            .as_ref()
            .and_then(|header| header.declaration().builtin);
        let target = MacroTarget::local(
            index,
            role.map_or(crate::expand::builtin::BuiltinKind::Bang, Builtin::kind),
        );
        self.macro_targets.insert(id, target);
        self.macros.resize(index + 1, None);
        self.macros[index] = Some(id);
        Ok((mode, resolver.facts.definitions[id.0 as usize].name))
    }
    fn publish_item(
        resolver: &mut crate::resolve::index::Resolver<'_>,
        work: &mut Work,
        publication: Publication,
    ) -> Result<(), Error> {
        let Publication {
            context,
            node,
            introduction,
            definitions: first,
            scopes: first_scope,
        } = publication;
        if introduction.0 != 0 {
            for index in first_scope..resolver.facts.scopes.len() {
                let scope = ScopeId(u32::try_from(index).map_err(|_| {
                    resolver.error(context, node, "too many introduced item scopes")
                })?);
                resolver
                    .facts
                    .introductions
                    .introduce_scope(scope, introduction);
            }
        }
        work.extend(resolver.facts);
        for index in first..resolver.facts.definitions.len() {
            let definition = &resolver.facts.definitions[index];
            if introduction.0 != 0 {
                let id = DefId(u32::try_from(index).map_err(|_| {
                    resolver.error(context, node, "too many early item definitions")
                })?);
                resolver
                    .facts
                    .introductions
                    .definitions
                    .insert(id, introduction);
            }
            if resolver.unnamed_constant(definition)? {
                continue;
            }
            let key = resolver.binding_key(definition)?;
            work.declared(&resolver.facts.bindings, key);
        }
        Ok(())
    }
    /// A block's scope, which may declare items and textual macros.
    pub fn block(
        &mut self,
        package: &mut Package,
        parent: ScopeId,
        module: ModuleId,
        node: NodeId,
        introduction: ExpansionId,
    ) -> Result<ScopeId, Error> {
        let file = package.modules[module.0 as usize].file;
        let mut resolver = self.state.bind(package);
        let context = resolver.context(module, parent);
        let scope = resolver.lexical_scope(context, node)?;
        self.state
            .facts
            .introductions
            .introduce_scope(scope, introduction);
        if super::super::container_scopes::block_has_items(package, file, node) {
            self.state.facts.introductions.introduce_block(scope);
        }
        self.work.extend(&self.state.facts);
        Ok(scope)
    }
    /// Any other lexical scope (closure, arm, loop, label, binder or `if`),
    /// created on first visit so later phases see each scope's real parent.
    pub fn lexical(
        &mut self,
        package: &mut Package,
        context: Context,
        node: NodeId,
        introduction: ExpansionId,
    ) -> Result<ScopeId, Error> {
        let scope = self.state.bind(package).lexical_scope(context, node)?;
        self.state
            .facts
            .introductions
            .introduce_scope(scope, introduction);
        self.work.extend(&self.state.facts);
        Ok(scope)
    }
    pub(super) fn note_coroutine_candidate(
        &mut self,
        package: &mut Package,
        site: (super::FileId, ModuleId),
        owner: NodeId,
        target: NodeId,
    ) {
        self.state
            .bind(package)
            .note_coroutine_candidate(site, owner, target);
    }
    /// Generic parameters are declared by resolution, after expansion.
    pub fn generic(&mut self, context: Context, node: NodeId, index: u32) {
        self.pending.push(Pending::Generic(context, node, index));
    }
    /// Resolution validates a textual macro's restricted visibility.
    pub fn macro_visibility(&mut self, context: Context, node: NodeId, visibility: Visibility) {
        if matches!(visibility, Visibility::Restricted(_)) {
            self.pending
                .push(Pending::Visibility(context, node, visibility));
        }
    }
    pub fn module(
        &mut self,
        package: &mut Package,
        context: Context,
        child: ModuleId,
        node: NodeId,
        visibility: Visibility,
        expansion: ExpansionId,
    ) -> Result<ScopeId, Error> {
        let mut resolver = self.state.bind(package);
        let access = resolver.visibility(context, visibility)?;
        let scope = resolver.new_scope(None, child, true)?;
        resolver
            .facts
            .introductions
            .introduce_scope(scope, expansion);
        resolver
            .facts
            .module_scopes
            .resize(resolver.package.modules.len(), ScopeId(0));
        resolver.facts.module_scopes[child.0 as usize] = scope;
        let name = resolver.package.modules[child.0 as usize].name;
        let id = DefId(
            u32::try_from(resolver.facts.definitions.len())
                .map_err(|_| resolver.error(context, node, "too many macro-path definitions"))?,
        );
        resolver.facts.definitions.push(Definition {
            name,
            namespace: Namespace::Type,
            kind: DefKind::Module,
            scope: context.scope,
            node: Some(NodeKey {
                file: context.file,
                node,
            }),
            access,
            members: Some(scope),
        });
        if expansion.0 != 0 {
            resolver
                .facts
                .introductions
                .definitions
                .insert(id, expansion);
        }
        resolver
            .facts
            .item_definitions
            .insert((context.module, node, Namespace::Type), id);
        self.work.extend(resolver.facts);
        Self::direct(&mut resolver, &mut self.work, context, node, id)?;
        Ok(scope)
    }
    pub fn definition(
        &mut self,
        package: &mut Package,
        context: Context,
        node: NodeId,
        name: NameId,
        exported: bool,
        introduced: (usize, ExpansionId, crate::expand::builtin::BuiltinKind),
    ) -> Result<(), Error> {
        let (index, expansion, kind) = introduced;
        let access = if exported {
            Access::Public
        } else {
            Access::Within(package.crate_root(context.module))
        };
        let mut resolver = self.state.bind(package);
        let id = DefId(
            u32::try_from(resolver.facts.definitions.len())
                .map_err(|_| resolver.error(context, node, "too many macro-path definitions"))?,
        );
        resolver.facts.definitions.push(Definition {
            name,
            namespace: Namespace::Macro,
            kind: DefKind::Macro,
            scope: context.scope,
            node: Some(NodeKey {
                file: context.file,
                node,
            }),
            access,
            members: None,
        });
        if expansion.0 != 0 {
            resolver
                .facts
                .introductions
                .definitions
                .insert(id, expansion);
        }
        // Hygienic lookups from this macro's expansions resume at its scope.
        resolver
            .facts
            .node_scopes
            .insert(context.module, context.file, node, context.scope);
        self.macro_targets
            .insert(id, MacroTarget::local(index, kind));
        self.macros.resize(index + 1, None);
        self.macros[index] = Some(id);
        if exported {
            // An exported macro is bound at the root of its own crate.
            let scope = resolver.crate_scope(context.module);
            Self::direct(
                &mut resolver,
                &mut self.work,
                Context { scope, ..context },
                node,
                id,
            )?;
        }
        Ok(())
    }
    fn direct(
        resolver: &mut crate::resolve::index::Resolver<'_>,
        work: &mut Work,
        context: Context,
        node: NodeId,
        target: DefId,
    ) -> Result<(), Error> {
        let definition = &resolver.facts.definitions[target.0 as usize];
        let access = definition.access;
        let mut key = resolver.binding_key(definition)?;
        // An exported legacy macro is published in the crate root while its
        // actual definition site and identifier context remain distinct.
        key.0 = context.scope;
        if resolver
            .facts
            .bindings
            .get_key(key)
            .is_some_and(|b| !matches!(b.origin, Origin::Glob(_)))
        {
            return Err(resolver.error(context, node, "duplicate macro-path binding"));
        }
        resolver.publish(
            key,
            Some(Binding {
                target,
                access,
                origin: Origin::Direct,
                ambiguous: false,
            }),
            work,
        )
    }
    pub fn import(
        &mut self,
        package: &mut Package,
        context: Context,
        node: NodeId,
        visibility: Visibility,
        textual: (TextScope, ExpansionId),
    ) -> Result<(), Error> {
        let first = self.state.facts.imports.len();
        let mut resolver = self.state.bind(package);
        let first_definition = resolver.facts.definitions.len();
        let access = resolver.visibility(context, visibility)?;
        resolver.import(context, node, access)?;
        self.work.extend(resolver.facts);
        for definition in &resolver.facts.definitions[first_definition..] {
            let key = resolver.binding_key(definition)?;
            self.work.declared(&resolver.facts.bindings, key);
        }
        let library_builtin = resolver.facts.imports[first..].iter().any(|import| {
            import
                .path
                .last()
                .is_some_and(|name| resolver.package.names.get(*name) == Builtin::OptionEnv.name())
        });
        let needs_test_prelude = resolver.facts.imports[first..].iter().any(|import| {
            import
                .path
                .last()
                .is_some_and(|name| resolver.package.names.get(*name) == Builtin::Test.name())
        });
        for index in first..resolver.facts.imports.len() {
            if textual.1.0 != 0 {
                resolver
                    .facts
                    .introductions
                    .imports
                    .insert(index, textual.1);
            }
            let import = &resolver.facts.imports[index];
            let text =
                (!import.absolute && !import.glob && import.path.len() == 1).then_some(textual);
            self.textual.push(text);
            self.text_queued.push(text.is_some());
            if text.is_some() {
                self.text_ready.push_back(index);
            }
        }
        if library_builtin {
            self.library_builtin(package, context, node)?;
        }
        if needs_test_prelude {
            self.test_prelude(package, context.file)?;
        }
        Ok(())
    }
    pub fn wake_textual(&mut self, index: usize) {
        if !self.text_queued[index] {
            self.text_queued[index] = true;
            self.text_ready.push_back(index);
        }
    }
    pub fn drive(
        &mut self,
        package: &mut Package,
        scopes: &mut Scopes,
        bindings: Bindings<'_>,
    ) -> Result<Vec<usize>, Error> {
        while let Some(index) = self.text_ready.pop_front() {
            self.text_queued[index] = false;
            let Some((scope, context)) = self.textual[index] else {
                continue;
            };
            let import = &self.state.facts.imports[index];
            let name = import.path[0];
            let item_context = crate::resolve::paths::Identified::imported(import)
                .context(0)
                .map_err(|e| Error::at(import.node.file, 0, e))?;
            let source = match bindings
                .textual(
                    scopes,
                    &self.state.facts.introductions.ancestry,
                    scope,
                    (name, item_context),
                    context,
                )
                .map_err(|e| Error::at(import.node.file, e.offset, e.message))?
            {
                textual::Lookup::Missing => TextualSource::Missing,
                textual::Lookup::Pending(scope) => {
                    scopes.watch(scope, Observer::Import(index));
                    TextualSource::Pending
                }
                textual::Lookup::Found(index) => {
                    let target = self.macros.get(index).copied().flatten().ok_or_else(|| {
                        Error::at(import.node.file, 0, "missing textual macro identity")
                    })?;
                    let definition = &self.state.facts.definitions[target.0 as usize];
                    TextualSource::Found(Binding {
                        target,
                        access: definition.access,
                        origin: Origin::Direct,
                        ambiguous: false,
                    })
                }
            };
            self.work.set_textual(index, source);
            if let TextualSource::Found(binding) = source {
                self.state.facts.textual_imports.insert(index, binding);
            } else {
                self.state.facts.textual_imports.remove(&index);
            }
        }
        self.state.bind(package).drive_imports(&mut self.work)?;
        let mut ready = Vec::new();
        for key in self.work.events.drain(..) {
            if !self.waiting.is_empty()
                && let Some(calls) = self.waiting.remove(&key)
            {
                let mut calls: Vec<_> = calls.into_iter().collect();
                calls.sort_unstable();
                ready.extend(calls);
            }
        }
        Ok(ready)
    }
    pub fn validate_textual(
        &mut self,
        package: &mut Package,
        call: &Call,
        request: usize,
        definition: usize,
    ) -> Result<(), Error> {
        let target = self
            .macros
            .get(definition)
            .copied()
            .flatten()
            .ok_or_else(|| call.diagnostic("missing textual macro identity"))?;
        let mut dependencies = Vec::new();
        let conflict = self.state.bind(package).textual_conflict(
            call.visit.path_scope,
            call.path[0],
            target,
            call.visit.introduction,
            &mut dependencies,
        );
        for key in dependencies {
            self.waiting.entry(key).or_default().insert(request);
        }
        if conflict {
            return Err(call.diagnostic("ambiguous textual and path-based macro binding"));
        }
        Ok(())
    }
    pub fn lookup(
        &mut self,
        package: &mut Package,
        call: &Call,
        request: usize,
    ) -> Result<Option<MacroTarget>, Error> {
        let context = Context {
            module: call.visit.module,
            file: call.file,
            scope: call.visit.path_scope,
            foreign: call.visit.foreign,
        };
        let node = call.visit.node;
        if matches!(call.grammar, super::CallGrammar::Attribute)
            && call
                .path
                .last()
                .is_some_and(|name| package.names.get(*name) == Builtin::Test.name())
        {
            self.test_prelude(package, call.file)?;
        }
        if matches!(call.grammar, super::CallGrammar::Bang(_))
            && call
                .path
                .last()
                .is_some_and(|name| package.names.get(*name) == Builtin::OptionEnv.name())
        {
            self.library_builtin(package, context, node)?;
        }
        let resolver = self.state.bind(package);
        let mut observed = Observations {
            selected: Some(Vec::new()),
            ..Observations::default()
        };
        let found = resolver.lookup_path(
            context,
            node,
            call.absolute,
            call.path.view(),
            LookupMode::Macro(crate::resolve::lookup::MacroFilter {
                kind: call.grammar.kind(),
                classify: &|target| {
                    self.macro_targets
                        .get(&target)
                        .copied()
                        .map(MacroTarget::kind)
                },
            }),
            Some(&mut observed),
        );
        let ambiguous =
            self.work
                .ambiguous_early_path(resolver.facts, &observed, call.visit.introduction);
        for key in observed.dependencies {
            self.waiting.entry(key).or_default().insert(request);
        }
        if ambiguous {
            return Err(call.diagnostic("ambiguous macro-expanded path binding"));
        }
        match found? {
            Lookup::Missing => Ok(None),
            Lookup::Found(binding) => Ok(self.macro_targets.get(&binding.target).copied()),
            Lookup::Associated(..) | Lookup::Member(..) | Lookup::SelfConstructor(..) => {
                Err(resolver.error(context, node, "associated items are not macro paths"))
            }
        }
    }
    fn library_builtin(
        &mut self,
        package: &mut Package,
        context: Context,
        node: NodeId,
    ) -> Result<(), Error> {
        // Source providers resolve their actual macro declarations through the
        // import worklist. A familiar final spelling cannot create a library.
        if package.uses_source_bindings() {
            return Ok(());
        }
        let name = package
            .names
            .intern(Builtin::OptionEnv.name())
            .map_err(|e| Error::at(context.file, 0, e))?;
        if self.state.facts.macro_prelude.contains_key(&name) {
            return Ok(());
        }
        let mut resolver = self.state.bind(package);
        let scope = resolver.prepare_library_value(
            context,
            node,
            crate::support::library_types::LibraryValue::EnvironmentOption,
        )?;
        let target = resolver.define(
            Definition {
                name,
                namespace: Namespace::Macro,
                kind: DefKind::BuiltinMacro,
                scope,
                node: None,
                access: Access::Public,
                members: None,
            },
            false,
        )?;
        resolver.facts.macro_prelude.insert(name, target);
        self.macro_targets
            .insert(target, MacroTarget::Builtin(Builtin::OptionEnv));
        self.work.extend(resolver.facts);
        self.work.declared(
            &resolver.facts.bindings,
            (scope, name, Namespace::Macro, ItemContext::ROOT),
        );
        Ok(())
    }

    /// Demand-driven publication uses the ordinary prelude and import journals.
    fn test_prelude(&mut self, package: &mut Package, file: super::FileId) -> Result<(), Error> {
        if package.uses_source_bindings() {
            return Ok(());
        }
        let name = package
            .names
            .intern(Builtin::Test.name())
            .map_err(|message| Error::at(file, 0, message))?;
        if self.state.facts.macro_prelude.contains_key(&name) {
            return Ok(());
        }
        let scope = self.state.facts.module_scopes[0];
        let target = DefId(
            u32::try_from(self.state.facts.definitions.len())
                .map_err(|_| Error::at(file, 0, "too many builtin macro definitions"))?,
        );
        self.state.facts.definitions.push(Definition {
            name,
            namespace: Namespace::Macro,
            kind: DefKind::BuiltinMacro,
            scope,
            node: None,
            access: Access::Public,
            members: None,
        });
        self.state.facts.macro_prelude.insert(name, target);
        self.macro_targets
            .insert(target, MacroTarget::Builtin(Builtin::Test));
        self.work.extend(&self.state.facts);
        self.work.declared(
            &self.state.facts.bindings,
            (scope, name, Namespace::Macro, ItemContext::ROOT),
        );
        Ok(())
    }
    /// `#[macro_use] extern crate krate;` puts every macro bound at that
    /// artifact's root, definition and re-export rows alike, into the
    /// macro-use prelude. A later crate's rows replace an earlier one's.
    pub(super) fn macro_use(
        &mut self,
        package: &mut Package,
        context: Context,
        node: NodeId,
        item: crate::syntax::item::Item,
    ) -> Result<(), Error> {
        if package.has_guests() {
            self.guest_macro_use(package, context, node, item);
            return Ok(());
        }
        let resolver = self.state.bind(package);
        let (Some(span), Some(crates), Some(external)) = (
            item.name,
            resolver.facts.crates.as_deref(),
            resolver.facts.extern_scope,
        ) else {
            return Ok(());
        };
        let name = resolver.package.name(context.file, span)?;
        let Some(root) = resolver
            .facts
            .bindings
            .get(external, name, Namespace::Type)
            .and_then(|binding| resolver.facts.definitions[binding.target.0 as usize].members)
        else {
            return Err(resolver.error(context, node, "macro_use requires an imported crate"));
        };
        if crates.macros().is_empty() {
            return Ok(());
        }
        let mut rows: Vec<_> = resolver
            .facts
            .bindings
            .scope(root)
            .filter(|&(_, namespace, _)| namespace == Namespace::Macro)
            .map(|(name, _, binding)| (binding.target, name))
            .collect();
        rows.sort_unstable_by_key(|&(id, name)| (id.0, name.0));
        let rows = rows.into_iter().map(|(id, name)| (name, id));
        let scope = resolver.facts.module_scopes[0];
        for (name, id) in rows {
            resolver.facts.macro_prelude.insert(name, id);
            self.work.extend(resolver.facts);
            self.work.declared(
                &resolver.facts.bindings,
                (scope, name, Namespace::Macro, ItemContext::ROOT),
            );
        }
        Ok(())
    }
    /// `#[macro_use] extern crate krate;` at a bring-up guest's root: the
    /// named crate's public root macros join that guest's macro-use prelude.
    /// The host names no other crate, so the attribute changes nothing there.
    fn guest_macro_use(
        &mut self,
        package: &mut Package,
        context: Context,
        node: NodeId,
        item: crate::syntax::item::Item,
    ) {
        let mut resolver = self.state.bind(package);
        let Some(provider) = resolver
            .facts
            .item_definitions
            .get(&(context.module, node, Namespace::Type))
            .and_then(|id| resolver.facts.definitions[id.0 as usize].members)
            .filter(|_| item.name.is_some())
        else {
            return;
        };
        let Some((scope, names)) = resolver.guest_macro_use(context.module, provider) else {
            return;
        };
        self.work.extend(resolver.facts);
        for name in names {
            self.work.declared(
                &resolver.facts.bindings,
                (scope, name, Namespace::Macro, ItemContext::ROOT),
            );
        }
    }
    /// Enter the next bring-up guest crate; return its root module and scope.
    pub(super) fn guest(
        &mut self,
        package: &mut Package,
        slot: crate::resolve::guests::CrateSlot,
    ) -> Result<(ModuleId, ScopeId), Error> {
        let root = self.state.bind(package).enter_guest(slot)?;
        self.work.extend(&self.state.facts);
        Ok(root)
    }
    /// Bind a procedural-macro crate and its entries; the entries'
    /// definitions in table order.
    pub(super) fn procedural_crate(
        &mut self,
        package: &mut Package,
        alias: &str,
        interface: &crate::expand::procedural::Interface,
    ) -> Result<Vec<DefId>, Error> {
        let entries = self
            .state
            .bind(package)
            .procedural_crate(alias, interface)?;
        self.work.extend(&self.state.facts);
        Ok(entries)
    }
    /// An authenticated imported row executes as this definition of its kind.
    pub(super) fn imported_macro(
        &mut self,
        id: DefId,
        index: usize,
        kind: crate::expand::builtin::BuiltinKind,
    ) {
        self.macro_targets
            .insert(id, MacroTarget::local(index, kind));
        self.macros.resize(index + 1, None);
        self.macros[index] = Some(id);
    }
    pub fn take_error(&mut self) -> Option<Error> {
        self.work.take_error()
    }
    /// The declared facts and the import worklist, which resolution finishes.
    pub fn finish(self) -> (crate::resolve::model::Resolution, Work, Vec<Pending>) {
        (self.state.facts, self.work, self.pending)
    }
}
