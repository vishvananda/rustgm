use super::spellings::Spellings;
use super::{
    ATOMIC_BUILTINS, ATOMIC_FLAG, AUTO_BUILTINS, Access, Arc, Artifact, Binding, BuildHasher,
    CALLABLE_BUILTINS, DefId, EXPORTED_MACROS, Graph, HashMap, HashSet, INLINE_PROMOTION,
    INLINE_ROOT, ItemRef, Key, Kind, MEMORY_BUILTINS, MEMORY_FLAG, MacroFrame, MetadataInputs,
    NameId, Namespace, OPTION_BUILTINS, OPTION_FLAG, ORDERING_FLAG, Origin, PRIMITIVE_BINDINGS,
    RESULT_BUILTINS, RESULT_FLAG, ROOT, ROOT_SCOPE, SOURCE_INTRINSICS, SOURCE_POLICIES,
    SOURCE_PROVIDER, SOURCE_SLICE_METHODS, ScopeFlags, ScopeId, Site, Syntax, Sysroot, Target,
    WireResult, Writer, api_policy, item_kind, item_tag, policies, source_bindings,
};
use crate::names::metadata::wire_index;

/// Binding-row linkage of a module's public unnamed trait import.
const ANONYMOUS_TRAIT: u8 = 3;

impl Graph {
    pub(in crate::names) fn install_metadata(
        &mut self,
        mut metadata: MetadataInputs,
    ) -> WireResult<()> {
        let count = metadata
            .artifacts
            .iter()
            .map(|a| a.definitions.len())
            .sum::<usize>();
        if count >= u32::MAX as usize - self.definitions.len() {
            return Err("invalid metadata declaration table size");
        }
        self.definitions.reserve_imports(count);
        let spellings = metadata
            .artifacts
            .iter()
            .filter_map(|a| a.spellings.as_ref())
            .map(Vec::len)
            .sum();
        self.names.reserve(spellings);
        let bindings = metadata.artifacts.iter().map(|a| a.bindings.len()).sum();
        self.slots.reserve(bindings);
        self.bindings
            .reserve(bindings, crate::names::SlotId::new(0), |id| {
                self.binding_hash.hash_one(self.slots[id.index()].key)
            });
        let mut names = Vec::with_capacity(metadata.artifacts.len());
        let mut constructor_types = Vec::new();
        for (artifact_index, artifact) in metadata.artifacts.iter_mut().enumerate() {
            let mut ids = vec![None; artifact.spellings.as_ref().map_or(0, |s| s.len() + 1)];
            self.install_metadata_declarations(
                artifact_index,
                artifact,
                &mut ids,
                &mut constructor_types,
            )?;
            for &ordinal in &artifact.privacy.types {
                self.definitions.header(artifact.def(ordinal)).private = true;
            }
            names.push(ids);
        }
        for artifact in &mut metadata.artifacts {
            if let Some(def) = artifact.private_slice_length() {
                self.definitions.header(def).private = true;
            }
            self.install_intrinsic_metadata(artifact)?;
            for &ordinal in &artifact.incoherent_inherent_heads {
                let def = artifact.def(ordinal as usize);
                if !matches!(self.def(def).kind, Kind::Struct | Kind::Enum | Kind::Trait) {
                    return Err("invalid incoherent inherent metadata owner");
                }
                self.incoherent_inherent_heads
                    .get_or_insert_with(Box::default)
                    .insert(def);
            }
            if let Some(pool) = &artifact.policy_pool {
                for (ordinal, policy) in pool.owners() {
                    self.validate_policy(artifact.def(ordinal), policy)?;
                }
                self.imported_policies.add(artifact.base, pool);
                continue;
            }
            let policies = if let Some(data) = Arc::get_mut(&mut artifact.data) {
                std::mem::take(&mut data.policies)
            } else {
                artifact.policies.clone()
            };
            for (ordinal, mut policy) in policies {
                let def = artifact.def(ordinal as usize);
                let kind = self.def(def).kind;
                policy.normalize_legacy_owner(kind);
                self.validate_policy(def, &policy)?;
                self.api_policies.insert(def, policy);
            }
        }
        self.install_bindings(metadata, names, &constructor_types)
    }

    fn validate_policy(&mut self, def: DefId, policy: &api_policy::Policy) -> WireResult<()> {
        let kind = self.def(def).kind;
        policy.validate_owner(kind)?;
        self.check_library_prefixes |= matches!(
            kind,
            Kind::Module
                | Kind::ExternCrate
                | Kind::Struct
                | Kind::Enum
                | Kind::Trait
                | Kind::Alias
                | Kind::ForeignType
                | Kind::Variant
        ) && policy.unstable();
        Ok(())
    }

    fn install_bindings(
        &mut self,
        mut metadata: MetadataInputs,
        names: Vec<Vec<Option<NameId>>>,
        constructor_types: &[(usize, DefId, usize)],
    ) -> WireResult<()> {
        for (artifact, mut ids) in metadata.artifacts.iter().zip(names) {
            let mut public = false;
            for range in &artifact.bindings {
                let mut row = artifact.row(range);
                let owner = row.word()? as usize;
                if owner >= artifact.definitions.len() {
                    return Err("invalid metadata binding owner index");
                }
                let owner = artifact.def(owner);
                let name = artifact.intern_name(self, &mut row, &mut ids)?;
                let item = ItemRef::read(&mut row)?;
                let linkage = if row.finished() { 0 } else { row.byte()? };
                row.finish()?;
                if linkage == 2 {
                    self.install_source_associated_owner(artifact, owner, name, item)?;
                    continue;
                }
                if linkage == ANONYMOUS_TRAIT {
                    let def = metadata.reference(self, artifact, item)?;
                    self.install_anonymous_trait(owner, name, def)?;
                    continue;
                }
                if linkage > 1 {
                    return Err("invalid metadata binding linkage");
                }
                let private = linkage == 1;
                let scope = self
                    .def(owner)
                    .members
                    .ok_or("invalid metadata binding owner")?;
                let def = if item.krate == PRIMITIVE_BINDINGS {
                    if private || self.def(owner).kind != Kind::Module {
                        return Err("invalid metadata primitive binding owner");
                    }
                    self.ensure_primitives();
                    self.primitive_definition(item.ordinal)
                        .ok_or("invalid metadata primitive ordinal")?
                } else {
                    metadata.reference(self, artifact, item)?
                };
                if private {
                    if public
                        || !artifact.is_source_provider()
                        || item.krate != 0
                        || self.def(owner).kind != Kind::Module
                        || !matches!(self.def(def).kind, Kind::Function | Kind::Const)
                        || self.def(def).name != name
                        || self.def(def).scope != ROOT_SCOPE
                    {
                        return Err("invalid metadata private value binding");
                    }
                    self.definitions.header(def).scope = scope;
                    self.definitions.header(def).private = true;
                } else {
                    public = true;
                }
                if !private && self.def(def).access == Access::LIBRARY_PRIVATE {
                    return Err("metadata publishes a private callable binding");
                }
                if self.scope(scope).flags.has(ScopeFlags::ASSOCIATED) {
                    if self.def(def).scope != ROOT_SCOPE
                        || metadata.locate(def).map(|(index, _)| index)
                            != metadata.locate(owner).map(|(index, _)| index)
                    {
                        return Err("invalid metadata trait member owner");
                    }
                    self.definitions.header(def).scope = scope;
                }
                let key = Key {
                    context: 0,
                    scope,
                    name,
                    namespace: self.def(def).namespace,
                };
                if self.scope(scope).flags.has(ScopeFlags::VARIANTS)
                    && self.def(def).kind == Kind::Variant
                    && self.foreign_non_exhaustive(def)
                {
                    let scope = &mut self.scopes[scope.index()];
                    scope.flags = scope.flags.with(ScopeFlags::FOREIGN_NON_EXHAUSTIVE_VARIANT);
                }
                if self
                    .replace_binding(
                        key,
                        Some(Binding {
                            def,
                            access: if private {
                                Access::LIBRARY_PRIVATE
                            } else {
                                Access::PUBLIC
                            },
                            origin: Origin::Direct,
                            ambiguous: false,
                        }),
                    )
                    .is_some()
                {
                    return Err("duplicate metadata binding");
                }
            }
        }
        for (name, artifact) in &metadata.aliases {
            self.extern_aliases.insert(
                self.names.intern(name),
                metadata.artifacts[*artifact].def(0),
            );
        }
        if let Sysroot::Client(provider) = &self.source_options.sysroot {
            let artifact = metadata
                .artifacts
                .iter()
                .find(|artifact| &artifact.identity == provider)
                .ok_or("missing selected source provider")?;
            self.install_metadata_prelude(&metadata, artifact);
            self.install_source_provider_metadata(artifact)?;
            let core = &artifact.identity;
            let mut roles = self
                .source_roles
                .take()
                .ok_or("missing source provider roles")?;
            for artifact in metadata
                .artifacts
                .iter()
                .filter(|artifact| !artifact.is_source_provider())
            {
                for &(role, ordinal) in &artifact.source_roles {
                    if role.std_role() && !artifact.dependencies.contains(core) {
                        return Err(
                            "std language item metadata requires the selected core provider",
                        );
                    }
                    roles.import(self, role, artifact.def(ordinal as usize))?;
                }
            }
            self.source_roles = Some(roles);
        }
        for &(artifact_index, constructor, ty_index) in constructor_types {
            let artifact = &metadata.artifacts[artifact_index];
            if let Some(owner) = self.constructor_owner_from_type(&metadata, artifact, ty_index)?
                && self.def(owner).kind == Kind::Struct
            {
                metadata.nominal_constructors.insert(owner, constructor);
            }
        }
        metadata.index_implementations(self)?;
        self.index_foreign_inherent_members(&metadata)?;
        self.metadata = Some(Box::new(metadata));
        Ok(())
    }

    fn constructor_owner_from_type(
        &self,
        metadata: &MetadataInputs,
        artifact: &Artifact,
        ty_index: usize,
    ) -> WireResult<Option<DefId>> {
        let Some(range) = artifact.types.get(ty_index) else {
            return Err("metadata type index out of bounds");
        };
        let mut row = artifact.row(range);
        let last_child = row.indices()?.last().map(|child| child as usize);
        match row.byte()? {
            8 | 12 => {
                let item = ItemRef::read(&mut row)?;
                if item.is_builtin() {
                    return Ok(None);
                }
                Ok(Some(metadata.reference(self, artifact, item)?))
            }
            7 => {
                let Some(result_ty) = last_child else {
                    return Ok(None);
                };
                self.aggregate_owner_from_type(metadata, artifact, result_ty, false)
            }
            _ => Ok(None),
        }
    }

    fn aggregate_owner_from_type(
        &self,
        metadata: &MetadataInputs,
        artifact: &Artifact,
        ty_index: usize,
        allow_builtin: bool,
    ) -> WireResult<Option<DefId>> {
        let Some(range) = artifact.types.get(ty_index) else {
            return Err("metadata type index out of bounds");
        };
        let mut row = artifact.row(range);
        let _ = row.indices()?;
        match row.byte()? {
            8 | 12 => {
                let item = ItemRef::read(&mut row)?;
                if !allow_builtin && item.is_builtin() {
                    return Ok(None);
                }
                Ok(Some(metadata.reference(self, artifact, item)?))
            }
            _ => Ok(None),
        }
    }

    pub(in crate::names) fn imported_alias_enum(&self, alias: DefId) -> Option<DefId> {
        let metadata = self.metadata.as_deref()?;
        let (krate, ordinal) = metadata.locate(alias)?;
        let artifact = &metadata.artifacts[krate];
        let mut row = artifact.row(artifact.definitions.get(ordinal as usize)?);
        let (kind, _) = item_kind(row.byte().ok()?).ok()?;
        if kind != Kind::Alias {
            return None;
        }
        artifact.name(&mut row).ok()?;
        let ty_index = row.word().ok()? as usize;
        let owner = self
            .aggregate_owner_from_type(metadata, artifact, ty_index, true)
            .ok()??;
        (self.def(owner).kind == Kind::Enum).then_some(owner)
    }

    fn install_metadata_declarations(
        &mut self,
        artifact_index: usize,
        artifact: &mut Artifact,
        ids: &mut [Option<NameId>],
        constructor_types: &mut Vec<(usize, DefId, usize)>,
    ) -> WireResult<()> {
        artifact.base = self.definitions.len();
        if artifact.definitions.is_empty()
            || artifact.definitions.len() >= u32::MAX as usize - artifact.base
        {
            return Err("invalid metadata declaration table size");
        }
        let mut owners = artifact.body_owners().peekable();
        let mut constructors = artifact
            .source_ordinals
            .as_ref()
            .map(|frame| frame.constructor_owners());
        let mut overrides = artifact
            .source_ordinals
            .iter()
            .flat_map(|frame| frame.override_owners())
            .peekable();
        for (ordinal, range) in artifact.definitions.iter().enumerate() {
            let mut row = artifact.row(range);
            let (kind, namespace) = item_kind(row.byte()?)?;
            if let Some(constructors) = &mut constructors
                && super::source_ordinals::value_constructor(kind, namespace)
                && constructors.next() != Some(wire_index(ordinal)?)
            {
                return Err("missing source constructor number");
            }
            let number = wire_index(ordinal)?;
            let body = owners
                .next_if(|&(owner, _)| owner == number)
                .map(|(_, flavor)| flavor);
            if overrides.next_if_eq(&number).is_some()
                && !body.is_some_and(|flavor| flavor.generic && !flavor.closure())
            {
                return Err("source override has no portable body");
            }
            if ordinal == 0 && kind != Kind::Module {
                return Err("metadata root is not a module");
            }
            if body.is_some_and(|body| match body.owner {
                super::BodyOwner::Initializer => kind != Kind::Const,
                super::BodyOwner::GeneratedBlock => {
                    !matches!(kind, Kind::AsyncBlock | Kind::GeneratorBlock)
                }
                _ => kind != Kind::Function,
            }) || matches!(kind, Kind::AsyncBlock | Kind::GeneratorBlock) && body.is_none()
            {
                return Err("invalid metadata body owner kind");
            }
            let name = artifact.intern_name(self, &mut row, ids)?;
            if kind == Kind::Macro {
                if artifact.builtins & EXPORTED_MACROS == 0 {
                    return Err("metadata macro declaration has no macro flag");
                }
                let frame = MacroFrame::read(&mut row, artifact)?;
                for scope in frame.item_scopes() {
                    let range = artifact
                        .definitions
                        .get(scope as usize)
                        .ok_or("invalid metadata macro scope index")?;
                    if item_kind(artifact.row(range).byte()?)?.0 != Kind::Module {
                        return Err("metadata macro scope is not a module");
                    }
                }
                if !row.finished() {
                    return Err("unexpected data in metadata macro declaration");
                }
            }
            let members = match kind {
                Kind::Module => Some(self.new_scope(
                    ROOT,
                    None,
                    ScopeFlags::BARRIER.with(ScopeFlags::METADATA_MODULE),
                )),
                Kind::Enum => Some(self.new_scope(ROOT, None, ScopeFlags::VARIANTS)),
                Kind::Trait => Some(self.new_scope(ROOT, None, ScopeFlags::ASSOCIATED)),
                _ => None,
            };
            let def = self.definitions.import(super::super::definitions::Header {
                name,
                scope: ROOT_SCOPE,
                private: body.is_some_and(|body| body.closure() || body.generated_block()),
                members,
                namespace,
                kind,
            });
            if kind == Kind::Constructor {
                let ty = row.word()? as usize;
                if ty >= artifact.types.len() {
                    return Err("metadata type index out of bounds");
                }
                constructor_types.push((artifact_index, def, ty));
            }
            if matches!(kind, Kind::Function | Kind::Static) {
                let (_, symbol) = artifact.symbol(&mut row)?;
                if body.is_some_and(super::BodyFlavor::closure) && !symbol.is_empty()
                    || kind == Kind::Static && symbol.is_empty()
                    || symbol.contains('\0')
                {
                    return Err("invalid native symbol in metadata");
                }
                if kind == Kind::Static && row.boolean()? {
                    self.imported_mutable_statics.insert(def);
                }
                if kind == Kind::Function {
                    let positions = row.indices()?.collect::<Vec<_>>();
                    if body.is_some_and(super::BodyFlavor::closure) {
                        let owner = row.word()? as usize;
                        let inline = row.word()?;
                        if owner >= ordinal
                            || !matches!(
                                self.def(artifact.def(owner)).kind,
                                Kind::Function | Kind::Const | Kind::Static
                            )
                        {
                            return Err("invalid metadata closure owner");
                        }
                        if inline != INLINE_ROOT
                            && artifact.inline_owner(inline).is_none_or(|(def, parent)| {
                                def != artifact.def(owner) || parent == INLINE_PROMOTION
                            })
                        {
                            return Err("invalid metadata closure inline owner");
                        }
                    }
                    if !positions.is_empty() {
                        if positions.iter().copied().collect::<HashSet<_>>().len()
                            != positions.len()
                        {
                            return Err("duplicate metadata legacy const position");
                        }
                        self.legacy_metadata
                            .get_or_insert_with(Box::default)
                            .positions
                            .insert(def, positions.into_boxed_slice());
                    }
                }
            }
        }
        Ok(())
    }

    fn install_anonymous_trait(
        &mut self,
        owner: DefId,
        name: NameId,
        def: DefId,
    ) -> WireResult<()> {
        let scope = self
            .def(owner)
            .members
            .filter(|_| self.def(owner).kind == Kind::Module)
            .ok_or("invalid metadata anonymous trait owner")?;
        if self.def(def).kind != Kind::Trait || self.def(def).name != name {
            return Err("invalid metadata anonymous trait binding");
        }
        self.imported_anonymous_types.push((scope, def));
        Ok(())
    }

    fn install_metadata_prelude(&mut self, metadata: &MetadataInputs, artifact: &Artifact) {
        let Some(provider) = self.implicit_source_provider() else {
            return;
        };
        let standard = self
            .implicit_standard_library()
            .then(|| metadata.standard_library(provider))
            .flatten();
        let root = standard.map_or_else(|| artifact.def(0), |root| metadata.macro_definition(root));
        self.imported_prelude = self.metadata_prelude_scope(root);
        // In 2015 the injected extern crate is a private item at the root,
        // independent of the per-module implicit prelude switch.
        if self.edition() == crate::edition::Edition::E2015 {
            let name = self
                .names
                .intern(if standard.is_some() { "std" } else { "core" });
            let key = Key {
                context: 0,
                scope: ROOT_SCOPE,
                namespace: Namespace::Type,
                name,
            };
            self.put_binding(key, Some(Binding::direct(root, Access::local(ROOT))));
        }
    }

    fn install_source_provider_metadata(&mut self, artifact: &Artifact) -> WireResult<()> {
        self.source_inherent_members = artifact.source_inherent_members(self)?;
        let mut roles = source_bindings::Roles::default();
        for &(role, ordinal) in &artifact.source_roles {
            roles.import(self, role, artifact.def(ordinal as usize))?;
        }
        roles
            .validate_member_owners(self)
            .map_err(|(_, message)| message)?;
        if let Some(methods) = artifact.slice_method_index() {
            let mut names = Vec::with_capacity(methods.len());
            for &ordinal in methods {
                let definition = self.def(artifact.def(ordinal as usize));
                if definition.kind != Kind::Function
                    || self
                        .scope(definition.scope)
                        .flags
                        .has(ScopeFlags::ASSOCIATED)
                {
                    return Err("invalid metadata slice method declaration");
                }
                if definition.access == Access::PUBLIC {
                    names.push(definition.name);
                }
            }
            names.sort_unstable();
            names.dedup();
            self.source_slice_method_names = Some(names.into_boxed_slice());
        }
        self.source_roles = Some(Box::new(roles));
        self.install_source_hooks();
        Ok(())
    }

    fn metadata_prelude_scope(&self, mut owner: DefId) -> Option<ScopeId> {
        for spelling in self.edition().prelude() {
            let scope = self.def(owner).members?;
            let name = self.names.find(spelling)?;
            owner = self
                .binding(Key {
                    context: 0,
                    scope,
                    name,
                    namespace: Namespace::Type,
                })?
                .def;
            if self.def(owner).kind != Kind::Module {
                return None;
            }
        }
        self.def(owner).members
    }

    fn install_source_associated_owner(
        &mut self,
        artifact: &Artifact,
        owner: DefId,
        name: NameId,
        item: ItemRef,
    ) -> WireResult<()> {
        if !artifact.is_source_provider()
            || item.krate != 0
            || !matches!(self.def(owner).kind, Kind::Trait | Kind::SelfType)
            || !artifact
                .source_roles
                .iter()
                .any(|&(role, ordinal)| ordinal == item.ordinal && role.requires_associated_owner())
        {
            return Err("invalid metadata source language item owner");
        }
        let def = artifact.def(item.ordinal as usize);
        if self.def(def).scope != ROOT_SCOPE || self.def(def).name != name {
            return Err("invalid metadata source language item binding");
        }
        let scope = self.def(owner).members.unwrap_or_else(|| {
            let scope = self.new_scope(ROOT, None, ScopeFlags::ASSOCIATED);
            self.definitions.header(owner).members = Some(scope);
            scope
        });
        self.definitions.header(def).scope = scope;
        Ok(())
    }
}

impl Graph {
    pub(in crate::names) fn trait_lookup_sites(
        &self,
    ) -> impl Iterator<Item = (Site, ScopeId)> + '_ {
        let paths = self.references.iter().filter_map(|reference| {
            if reference.namespace != Namespace::Value {
                return None;
            }
            match reference.target {
                Target::Associated(_) => Some((reference.site, reference.scope)),
                Target::Def(def)
                    if self.def(def).kind == Kind::Function
                        && self
                            .scope(self.def(def).scope)
                            .flags
                            .has(ScopeFlags::ASSOCIATED)
                        && matches!(self.syntax(reference.site), Syntax::Path(..)) =>
                {
                    Some((reference.site, reference.scope))
                }
                _ => None,
            }
        });
        self.method_scopes
            .iter()
            .map(|(&site, &scope)| (site, scope))
            .chain(paths)
    }

    pub(in crate::names) fn visible_imported_traits(&self) -> Vec<DefId> {
        let mut scopes = HashSet::default();
        let mut traits = Vec::new();
        let prelude = self.source_prelude_scope();
        let mut names = HashSet::default();
        let mut scratch = String::new();
        let mut complete = true;
        for (site, scope) in self.trait_lookup_sites() {
            if let Some(word) = self.trait_lookup_name(site) {
                if let Some(name) = self
                    .names
                    .find(crate::interner::normalize(word, &mut scratch))
                {
                    names.insert(name);
                }
            } else {
                complete = false;
            }
            let module = self.scope(scope).module;
            if !self.modules.get(module).no_prelude
                && let Some(prelude) = prelude
            {
                scopes.insert(prelude);
            }
            let mut next = Some(scope);
            while let Some(scope) =
                next.filter(|&scope| self.scope(scope).module == module && scopes.insert(scope))
            {
                next = self.scope(scope).parent;
            }
        }
        if scopes.is_empty() {
            return traits;
        }
        for &scope in &scopes {
            let mut slot = self.scope(scope).first;
            while let Some(id) = slot {
                let entry = &self.slots[id.index()];
                slot = entry.next;
                if entry.key.namespace == Namespace::Type
                    && let Some(binding) = entry.binding
                    && self.def(binding.def).kind == Kind::Trait
                    && self.def(binding.def).site.is_none()
                    && self.allows(binding.access, self.scope(scope).module)
                {
                    traits.push(binding.def);
                }
            }
        }
        traits.extend(
            self.anonymous_types()
                .iter()
                .filter_map(|&(scope, def, _)| {
                    (scopes.contains(&scope)
                        && self.def(def).kind == Kind::Trait
                        && self.def(def).site.is_none())
                    .then_some(def)
                }),
        );
        traits.sort_unstable();
        traits.dedup();
        // Only a trait declaring the requested member contributes a candidate.
        // Explicit paths, bounds, and supertraits are loaded independently by
        // the normal declaration worklist. Older artifacts need not publish
        // a complete member directory, so leave those scopes unfiltered.
        if complete && let Some(metadata) = &self.metadata {
            traits.retain(|&def| {
                let Some((krate, _)) = metadata.locate(def) else {
                    return true;
                };
                if metadata.artifacts[krate].spellings.is_none() {
                    return true;
                }
                let Some(scope) = self.def(def).members else {
                    return true;
                };
                let mut next = self.scope(scope).first;
                while let Some(id) = next {
                    let slot = &self.slots[id.index()];
                    if names.contains(&slot.key.name) {
                        return true;
                    }
                    next = slot.next;
                }
                false
            });
        }
        traits
    }

    fn trait_lookup_name(&self, site: Site) -> Option<&str> {
        let file = self.modules.file(site.file);
        let mut node = site.node;
        loop {
            match file.arena.node(node).kind {
                Syntax::MethodCall(_, name, _) | Syntax::MethodName(name) => {
                    return Some(file.source.spelling(name));
                }
                Syntax::GenericMethodCall(_, method, _) | Syntax::Qualified(_, _, method) => {
                    node = method;
                }
                Syntax::Path(_, segments) => node = file.arena.children(segments).next_back()?,
                Syntax::Applied(head, ..) => node = head,
                Syntax::Name => return Some(file.source.spelling(file.span(node))),
                _ => return None,
            }
        }
    }

    pub(in crate::names) fn has_metadata_body(&self, def: DefId) -> bool {
        self.metadata.as_ref().is_some_and(|metadata| {
            metadata
                .locate(def)
                .and_then(|(krate, ordinal)| metadata.artifacts[krate].flavor(ordinal))
                .is_some_and(super::BodyFlavor::has_code)
        })
    }
}

impl MetadataInputs {
    pub(in crate::names) fn nominal_constructor(&self, owner: DefId) -> Option<DefId> {
        self.nominal_constructors.get(&owner).copied()
    }
}

pub(in crate::names) struct Exports {
    pub(in crate::names) definitions: Vec<DefId>,
    ordinals: HashMap<DefId, u32>,
    spellings: Option<Spellings>,
    pub(in crate::names) proofs: Option<super::proofs::Proofs>,
    bindings: Vec<(u32, NameId, ItemRef)>,
    pub(in crate::names) privacy: super::SourcePrivacy,
    source_associated_owners: Vec<(u32, NameId, ItemRef)>,
    anonymous_traits: Vec<(u32, NameId, ItemRef)>,
    macro_scopes: Option<Box<HashSet<ScopeId>>>,
    pub(in crate::names) builtins: u16,
}

impl Exports {
    pub(in crate::names) fn publishes_macro_scope(&self, scope: ScopeId) -> bool {
        self.macro_scopes
            .as_ref()
            .is_some_and(|scopes| scopes.contains(&scope))
    }

    pub(in crate::names) fn ordinal(&self, def: DefId) -> Option<u32> {
        self.ordinals.get(&def).copied()
    }

    pub(in crate::names) fn write_closure_header(&self, out: &mut Writer) -> WireResult<()> {
        out.byte(item_tag(Kind::Function, Namespace::Value)?);
        if self.spellings.is_some() {
            out.compact_word(0);
            out.compact_word(0);
        } else {
            out.string("$closure")?;
            out.string("")?;
        }
        out.count(0)?;
        Ok(())
    }

    pub(in crate::names) fn write_generated_block_header(
        &self,
        kind: Kind,
        out: &mut Writer,
    ) -> WireResult<()> {
        out.byte(item_tag(kind, Namespace::Value)?);
        if self.spellings.is_some() {
            out.compact_word(0);
        } else {
            out.string("_")?;
        }
        Ok(())
    }

    pub(in crate::names) fn collect(graph: &Graph) -> WireResult<Self> {
        let mut table = Self {
            definitions: Vec::new(),
            ordinals: HashMap::default(),
            proofs: (graph.source_options.bodies.portable
                && !graph.source_options.bodies.generated)
                .then(super::proofs::Proofs::default),
            spellings: (graph.source_options.bodies.portable
                && !graph.source_options.bodies.generated)
                .then(Spellings::default),
            bindings: Vec::new(),
            privacy: super::SourcePrivacy::default(),
            source_associated_owners: Vec::new(),
            anonymous_traits: Vec::new(),
            macro_scopes: None,
            builtins: 0,
        };
        let root = graph
            .modules
            .get(ROOT)
            .definition
            .ok_or("missing root module definition")?;
        table.reference(graph, root);
        let mut index = 0;
        while let Some(&owner) = table.definitions.get(index) {
            if let Some(scope) = graph.def(owner).members {
                let mut slot = graph.scope(scope).first;
                while let Some(id) = slot {
                    let entry = &graph.slots[id.index()];
                    slot = entry.next;
                    if let Some(binding) = entry.binding
                        && entry.key.context == 0
                        && binding.access == Access::PUBLIC
                        && !binding.ambiguous
                    {
                        if graph.def(binding.def).kind == Kind::Macro {
                            table.builtins |= EXPORTED_MACROS;
                            if let Some(module) = graph.opaque_macro_module(binding.def) {
                                for module in graph.module_ancestors(module) {
                                    let owner = graph
                                        .modules
                                        .get(module)
                                        .definition
                                        .ok_or("macro scope has no definition")?;
                                    let scope = graph
                                        .def(owner)
                                        .members
                                        .ok_or("missing exported module scope")?;
                                    if !table
                                        .macro_scopes
                                        .get_or_insert_with(Box::default)
                                        .insert(scope)
                                    {
                                        break;
                                    }
                                    table.reference(graph, owner);
                                }
                            }
                        }
                        let target = if graph.def(binding.def).kind == Kind::Primitive {
                            let ordinal = binding.def.index()
                                - graph
                                    .primitive_base
                                    .ok_or("missing primitive definitions")?
                                    .index();
                            ItemRef {
                                krate: PRIMITIVE_BINDINGS,
                                ordinal: wire_index(ordinal)?,
                            }
                        } else {
                            table.reference(graph, binding.def)
                        };
                        table.bindings.push((
                            u32::try_from(index).map_err(|_| "metadata binding index overflow")?,
                            entry.key.name,
                            target,
                        ));
                    } else if graph.compact_layout()
                        && entry.key.context == 0
                        && entry.key.namespace == Namespace::Value
                        && let Some(binding) = entry.binding
                        && !binding.ambiguous
                        && binding.origin == Origin::Direct
                        && binding.access != Access::PUBLIC
                        && graph.def(owner).kind == Kind::Module
                    {
                        // Only remember the spelling and owner for diagnostics.
                        // This must never cause the value or body to be exported.
                        table
                            .privacy
                            .values
                            .push((index, graph.names.get(entry.key.name).into()));
                    }
                }
                if graph.def(owner).kind == Kind::Module {
                    table.record_anonymous_traits(graph, index, scope)?;
                }
            }
            index += 1;
        }
        if graph.source_provider()
            && let Some(roles) = &graph.source_roles
        {
            table.record_source_roles(graph, roles)?;
        }
        for role in [
            source_bindings::Role::Start,
            source_bindings::Role::Termination,
        ] {
            if let Some(def) = graph
                .role(role)
                .filter(|&def| graph.def(def).site.is_some())
            {
                table.reference(graph, def);
            }
        }
        for &def in &table.definitions {
            let definition = graph.def(def);
            item_tag(definition.kind, definition.namespace)?;
        }
        Ok(table)
    }

    /// Publish a module's public unnamed trait imports, such as
    /// `pub use crate::Trait as _;`. They have no name to bind, but a
    /// client's glob of the module brings each trait into scope.
    fn record_anonymous_traits(
        &mut self,
        graph: &Graph,
        owner: usize,
        scope: ScopeId,
    ) -> WireResult<()> {
        let rows = graph.anonymous_types();
        let first = rows.partition_point(|&(row, _, _)| row < scope);
        let owner = u32::try_from(owner).map_err(|_| "metadata binding index overflow")?;
        for &(_, def, access) in rows[first..]
            .iter()
            .take_while(|&&(row, _, _)| row == scope)
        {
            if access == Access::PUBLIC && graph.def(def).kind == Kind::Trait {
                let target = self.reference(graph, def);
                self.anonymous_traits
                    .push((owner, graph.def(def).name, target));
            }
        }
        Ok(())
    }

    fn record_source_roles(
        &mut self,
        graph: &Graph,
        roles: &source_bindings::Roles,
    ) -> WireResult<()> {
        let mut trait_owners: HashMap<_, _> = roles
            .iter()
            .filter(|(role, _)| role.requires_associated_owner())
            .map(|(_, def)| (graph.def(def).scope, None))
            .collect();
        if !trait_owners.is_empty() {
            for (index, definition) in graph.definitions.iter().enumerate() {
                if definition.kind == Kind::Trait
                    && let Some(scope) = definition.members
                    && let Some(owner) = trait_owners.get_mut(&scope)
                {
                    *owner = Some(DefId::new(index));
                }
            }
        }
        let public = wire_index(self.definitions.len())?;
        for (role, def) in roles.iter() {
            let reference = self.reference(graph, def);
            if role.requires_associated_owner() {
                let owner = trait_owners[&graph.def(def).scope];
                self.record_source_associated_owner(graph, def, reference, owner, public)?;
            }
        }
        Ok(())
    }

    fn record_source_associated_owner(
        &mut self,
        graph: &Graph,
        def: DefId,
        reference: ItemRef,
        trait_owner: Option<DefId>,
        public: u32,
    ) -> WireResult<()> {
        let definition = graph.def(def);
        let scope = definition.scope;
        let key = Key {
            context: 0,
            scope,
            name: definition.name,
            namespace: definition.namespace,
        };
        if trait_owner
            .and_then(|owner| self.ordinal(owner))
            .is_some_and(|ordinal| ordinal < public)
            && graph.binding(key).is_some_and(|binding| {
                binding.def == def && binding.access == Access::PUBLIC && !binding.ambiguous
            })
        {
            return Ok(());
        }
        let owner = trait_owner
            .or_else(|| {
                let key = Key {
                    context: 0,
                    scope,
                    name: graph.names.find("Self")?,
                    namespace: Namespace::Type,
                };
                let owner = graph.binding(key)?.def;
                (graph.def(owner).kind == Kind::SelfType && graph.def(owner).scope == scope)
                    .then_some(owner)
            })
            .ok_or("source language item has no associated declaration owner")?;
        let owner = self.reference(graph, owner).ordinal;
        self.source_associated_owners
            .push((owner, definition.name, reference));
        Ok(())
    }

    pub(in crate::names) fn reference(&mut self, graph: &Graph, def: DefId) -> ItemRef {
        let def = graph.extern_target(def);
        if let Some(headers) = &graph.call_traits
            && let Some(ordinal) = graph
                .call_trait(def)
                .map(|kind| kind as u32)
                .or_else(|| (headers.output == def).then_some(3))
        {
            self.builtins |= 1;
            return ItemRef {
                krate: CALLABLE_BUILTINS,
                ordinal,
            };
        }
        if def.index() < graph.definitions.len()
            && graph.def(def).kind == Kind::BuiltinTrait
            && let Some(marker) = graph.auto_marker(def)
        {
            let ordinal = marker as u32;
            self.builtins |= 2 << ordinal;
            return ItemRef {
                krate: AUTO_BUILTINS,
                ordinal,
            };
        }
        if let Some(ordinal) = graph.memory_builtin_ordinal(def) {
            self.builtins |= MEMORY_FLAG;
            return ItemRef {
                krate: MEMORY_BUILTINS,
                ordinal,
            };
        }
        if let Some(ordinal) = graph.atomic_builtin_ordinal(def) {
            self.builtins |= if ordinal < Graph::ATOMIC_ORDERING_LEN {
                ORDERING_FLAG
            } else {
                ATOMIC_FLAG
            };
            return ItemRef {
                krate: ATOMIC_BUILTINS,
                ordinal,
            };
        }
        if let Some(ordinal) = graph.result_builtin_ordinal(def) {
            self.builtins |= RESULT_FLAG;
            return ItemRef {
                krate: RESULT_BUILTINS,
                ordinal,
            };
        }
        if let Some(ordinal) = graph.option_builtin_ordinal(def) {
            self.builtins |= OPTION_FLAG;
            return ItemRef {
                krate: OPTION_BUILTINS,
                ordinal,
            };
        }
        if let Some((index, ordinal)) = graph
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.locate(def))
        {
            return ItemRef {
                krate: crate::arena_index::slot(index).get(),
                ordinal,
            };
        }
        let ordinal = *self.ordinals.entry(def).or_insert_with(|| {
            let ordinal = crate::arena_index::offset(self.definitions.len());
            self.definitions.push(def);
            ordinal
        });
        ItemRef { krate: 0, ordinal }
    }

    pub(in crate::names) fn write_header(
        &mut self,
        graph: &Graph,
        def: DefId,
        symbol: Option<&str>,
        prefix: &str,
        out: &mut Writer,
    ) -> WireResult<()> {
        let definition = graph.def(def);
        // Synthetic closures and generated blocks have separate headers
        // and may not have entries in the source definition table.
        if graph.compact_layout()
            && matches!(definition.kind, Kind::Struct | Kind::Enum)
            && definition.access != Access::PUBLIC
        {
            let ordinal = self
                .ordinal(def)
                .ok_or("private type has no export ordinal")?;
            self.privacy.types.push(ordinal as usize);
        }
        out.byte(item_tag(definition.kind, definition.namespace)?);
        Spellings::write(&mut self.spellings, graph, definition.name, out)?;
        if matches!(definition.kind, Kind::Function | Kind::Static) {
            let symbol = symbol.ok_or("export has no native symbol")?;
            if self.spellings.is_some() {
                let suffix = symbol.strip_prefix(prefix).filter(|s| !s.is_empty());
                let name = suffix.unwrap_or(symbol);
                let size = name.len() * 2 + usize::from(suffix.is_some());
                out.compact_count(size)?;
                out.0.extend_from_slice(name.as_bytes());
            } else {
                out.string(symbol)?;
            }
        }
        if definition.kind == Kind::Function {
            let positions = graph
                .legacy_metadata
                .as_ref()
                .and_then(|legacy| legacy.positions.get(&def))
                .map_or(&[][..], Box::as_ref);
            out.count(positions.len())?;
            for &position in positions {
                out.word(position);
            }
        }
        if definition.kind == Kind::Static {
            out.byte(graph.mutable_static(def).into());
        }
        Ok(())
    }

    pub(in crate::names) fn write_source_roles(
        &self,
        graph: &Graph,
        slice_methods: &[u32],
        source_ordinals: Option<&HashSet<DefId>>,
        indexed: bool,
        out: &mut Writer,
    ) -> WireResult<()> {
        let roles = graph
            .source_roles
            .as_ref()
            .filter(|_| graph.source_provider());
        let mut policies: Vec<_> = graph
            .api_policies
            .iter()
            .filter_map(|(def, policy)| self.ordinal(*def).map(|ordinal| (ordinal, policy)))
            .collect();
        policies.sort_unstable_by_key(|(ordinal, _)| *ordinal);
        let mut intrinsics: Vec<_> = graph
            .source_intrinsics
            .iter()
            .filter_map(|&(def, _)| self.ordinal(def))
            .collect();
        intrinsics.sort_unstable();
        let mut flags = self.builtins;
        if !intrinsics.is_empty() {
            flags |= SOURCE_INTRINSICS;
        }
        if !slice_methods.is_empty() {
            flags |= SOURCE_SLICE_METHODS;
        }
        if roles.is_some() {
            flags |= SOURCE_PROVIDER;
        }
        if !policies.is_empty() {
            flags |= SOURCE_POLICIES;
        }
        out.0.extend(flags.to_le_bytes());
        if let Some(roles) = roles {
            roles.write(|def| Some(self.ordinals[&def]), out)?;
        }
        if indexed && !policies.is_empty() {
            policies::write(&policies, out)?;
        } else if !policies.is_empty() {
            out.count(policies.len())?;
            for (ordinal, policy) in policies {
                out.word(ordinal);
                policy.write(out)?;
            }
        }
        if !intrinsics.is_empty() {
            out.count(intrinsics.len())?;
            for ordinal in intrinsics {
                out.word(ordinal);
            }
        }
        if !slice_methods.is_empty() {
            let private = graph
                .role(source_bindings::Role::SliceLen)
                .is_some_and(|def| graph.def(def).access != Access::PUBLIC);
            out.count(slice_methods.len() + usize::from(private))?;
            if private {
                out.word(0);
            }
            for &ordinal in slice_methods {
                out.word(ordinal);
            }
        }
        if let Some(overrides) = source_ordinals {
            super::source_ordinals::Ordinals::write(graph, self, overrides, out)?;
        }
        super::source_ordinals::write_identities(self, out);
        super::defining_paths::Paths::write(graph, self, out)?;
        if !graph.source_provider()
            && let Some(roles) = &graph.source_roles
            && roles.iter().any(|(role, def)| {
                role.client_role(graph.source_crate_name.as_deref().unwrap_or_default())
                    && self.ordinal(def).is_some()
            })
        {
            out.0.extend(b"ALC1");
            roles.write(|def| self.ordinal(def), out)?;
        }
        if let Some(heads) = &graph.incoherent_inherent_heads {
            let mut local: Vec<_> = heads
                .iter()
                .filter_map(|&head| self.ordinal(head))
                .collect();
            if !local.is_empty() {
                local.sort_unstable();
                out.0.extend(b"INH1");
                out.count(local.len())?;
                for ordinal in local {
                    out.word(ordinal);
                }
            }
        }
        Ok(())
    }

    pub(in crate::names) fn write_bindings(
        &mut self,
        graph: &Graph,
        out: &mut Writer,
    ) -> WireResult<()> {
        let private: Vec<_> = if graph.source_provider() {
            self.definitions
                .iter()
                .enumerate()
                .filter_map(|(ordinal, &def)| {
                    let (owner, name) = self.private_module_value_binding(graph, def)?;
                    Some((owner, name, ordinal))
                })
                .collect()
        } else {
            Vec::new()
        };
        out.count(
            self.bindings.len()
                + private.len()
                + self.source_associated_owners.len()
                + self.anonymous_traits.len(),
        )?;
        for (owner, name, ordinal) in private {
            let ordinal = wire_index(ordinal)?;
            out.row(|row| {
                row.word(owner);
                Spellings::write(&mut self.spellings, graph, name, row)?;
                ItemRef { krate: 0, ordinal }.write(row);
                row.byte(1);
                Ok(())
            })?;
        }
        for &(owner, name, target) in &self.source_associated_owners {
            out.row(|row| {
                row.word(owner);
                Spellings::write(&mut self.spellings, graph, name, row)?;
                target.write(row);
                row.byte(2);
                Ok(())
            })?;
        }
        for &(owner, name, target) in &self.bindings {
            out.row(|row| {
                row.word(owner);
                Spellings::write(&mut self.spellings, graph, name, row)?;
                target.write(row);
                Ok(())
            })?;
        }
        for &(owner, name, target) in &self.anonymous_traits {
            out.row(|row| {
                row.word(owner);
                Spellings::write(&mut self.spellings, graph, name, row)?;
                target.write(row);
                row.byte(ANONYMOUS_TRAIT);
                Ok(())
            })?;
        }
        if let Some(pool) = &self.spellings {
            pool.finish(graph, out)?;
        }
        Ok(())
    }

    pub(in crate::names) fn private_module_value_binding(
        &self,
        graph: &Graph,
        def: DefId,
    ) -> Option<(u32, NameId)> {
        let declaration = graph.definitions.get(def.index())?;
        if !graph.source_provider()
            || !matches!(declaration.kind, Kind::Function | Kind::Const)
            || declaration.access == Access::PUBLIC
        {
            return None;
        }
        let owner = graph
            .modules
            .get(graph.scope(declaration.scope).module)
            .definition?;
        let scope = graph.def(owner).members?;
        let name = declaration.name;
        let binding = graph.binding(Key {
            context: 0,
            scope,
            name,
            namespace: Namespace::Value,
        })?;
        (binding.def == def && binding.origin == Origin::Direct && !binding.ambiguous)
            .then_some((self.ordinal(owner)?, name))
    }
}
