//! Completed configured owners reserve source identities before semantic queries.
use super::{
    Source, SourceCore,
    policy::Feature,
    role_attributes::{HeaderAttribute, HeaderAttributes},
};
use crate::support::hash::{HashMap, HashSet};
use crate::{
    resolve::{
        model::{DefId, DefKind, Resolution, ScopeId},
        package::{Error, Package},
        unit::{FileId, NodeKey, Unit},
    },
    support::{
        bindings::{LangItem, SourceIntrinsic},
        crates::CrateIdentity,
    },
    syntax::{
        ast::Kind,
        attribute::{Attribute, Input},
        item::ItemKind,
        token_tree::Forest,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub definition: DefId,
    pub parent: Option<DefId>,
    pub origin: NodeKey,
}
#[derive(Clone, Copy)]
pub struct IntrinsicDeclaration {
    pub declaration: Declaration,
    pub kind: SourceIntrinsic,
}
pub struct Reservations {
    pub provider: CrateIdentity,
    pub root: ScopeId,
    languages: [Option<Declaration>; LangItem::ALL.len()],
    intrinsics: HashMap<DefId, IntrinsicDeclaration>,
    denied_implementations: HashSet<DefId>,
    pub(super) header_attributes: [HeaderAttributes; LangItem::ALL.len()],
    pub(super) diagnostics: [Option<Declaration>; 35],
    pub(super) extra_diagnostics: Option<Box<super::diagnostic_extras::Column>>,
    pub steps: usize,
}
impl Reservations {
    pub(super) fn reserve_diagnostic_auto(
        &mut self,
        role: LangItem,
        declaration: Declaration,
    ) -> Result<(), &'static str> {
        let slot = &mut self.languages[role.index()];
        if slot.is_some() {
            return Err("duplicate source diagnostic identity");
        }
        *slot = Some(declaration);
        self.steps = self.steps.saturating_add(1);
        Ok(())
    }

    #[must_use]
    pub fn language(&self, kind: LangItem) -> Option<Declaration> {
        if kind == LangItem::Send {
            self.diagnostics[super::annotations::DiagnosticItem::Send.index()]
        } else {
            self.languages[kind.index()]
        }
    }
    /// Reserved identity classifies argument syntax, never implementation evidence.
    #[must_use]
    pub fn callable(&self, definition: DefId) -> Option<crate::support::call_traits::CallTrait> {
        use crate::support::call_traits::CallTrait;
        [
            (LangItem::Fn, CallTrait::Fn),
            (LangItem::FnMut, CallTrait::FnMut),
            (LangItem::FnOnce, CallTrait::FnOnce),
        ]
        .into_iter()
        .find_map(|(role, kind)| {
            self.language(role)
                .filter(|d| d.definition == definition)
                .map(|_| kind)
        })
    }
    pub fn intrinsics(&self) -> impl Iterator<Item = IntrinsicDeclaration> + '_ {
        self.intrinsics.values().copied()
    }
    #[must_use]
    pub fn intrinsic(&self, definition: DefId) -> Option<IntrinsicDeclaration> {
        self.intrinsics.get(&definition).copied()
    }
    #[must_use]
    pub fn denies_implementation(&self, definition: DefId) -> bool {
        self.denied_implementations.contains(&definition)
    }
    /// Checked diagnostic declaration data only; no layout or nonnull proof.
    pub(crate) fn nonnull_declaration(&self) -> Option<Declaration> {
        self.diagnostics[super::annotations::DiagnosticItem::NonNull.index()]
    }
    /// Reserved diagnostic identity only; callers still validate its actual header.
    pub(crate) fn eq_declaration(&self) -> Option<Declaration> {
        self.diagnostics[super::annotations::DiagnosticItem::Eq.index()]
    }
    /// Reserved diagnostic identity for the bound of the formatting panic role.
    pub(crate) fn display_declaration(&self) -> Option<Declaration> {
        self.diagnostics[super::annotations::DiagnosticItem::Display.index()]
    }
    /// Actual enum owner of the diagnostic-owned Result variants.
    pub(crate) fn result_declaration(&self) -> Option<Declaration> {
        self.diagnostics[super::annotations::DiagnosticItem::Result.index()]
    }
    /// Reserved diagnostic declaration, used after the trait headers are checked.
    pub(crate) fn debug_declaration(&self) -> Option<Declaration> {
        self.diagnostics[super::annotations::DiagnosticItem::Debug.index()]
    }
    /// Diagnostic attributes attach to the exact source declaration, never its spelling.
    pub(crate) fn extra_diagnostic_names(
        &self,
        owner: NodeKey,
    ) -> impl Iterator<Item = crate::support::names::NameId> + '_ {
        self.extra_diagnostics
            .iter()
            .flat_map(move |column| column.names_at(owner))
    }
    pub(crate) fn role_attributes(&self, role: LangItem) -> HeaderAttributes {
        self.header_attributes[role.index()]
    }
}
#[derive(Clone, Copy)]
pub(super) enum Claim {
    Language(LangItem),
    PanicHandler,
    Intrinsic,
    DenyImplementations,
    BuiltinMacro(crate::expand::builtin::Builtin),
    Header(HeaderAttribute),
    TrivialFieldReads,
    NonNullDocumentation,
    NeverNullLint,
    DiagnosticItem(super::annotations::DiagnosticItem),
}

pub(in crate::resolve) fn finish(
    package: &mut Package,
    facts: &mut Resolution,
    values: Option<&crate::resolve::expansion::metavalues::Values>,
) -> Result<(), Error> {
    let mut library = if package.library.is_some()
        || package.macro_context().map_err(Error::unlocated)?.is_some()
    {
        Some(crate::resolve::stability::Draft::for_package(package)?)
    } else {
        None
    };
    let mut extra = super::diagnostic_extras::Draft::with_values(values);
    let claims = claims(package, facts, &mut library, &mut extra, values)?;
    let pending_library =
        crate::resolve::stability::fn_allowances::prepare_library(package, &mut library)?;
    let mut inventory =
        crate::resolve::stability::complete(package, facts, library, pending_library.as_deref())?;
    let (mut reserved, local_handler) = if package.source_client().is_some() {
        (None, reserve_client_handler(package, facts, &claims)?)
    } else {
        (reserve_all(package, facts, &claims)?, None)
    };
    let column = extra
        .seal(&mut package.names)
        .map_err(|message| extra.error(message))?;
    if let Some(reserved) = &mut reserved {
        reserved.steps = reserved.steps.saturating_add(extra.steps());
        reserved.extra_diagnostics = column;
    } else if column.is_some() {
        return Err(Error::unlocated(
            "diagnostic data requires its actual source provider",
        ));
    }
    // Both drafts are complete before either owner publishes new state.
    if let Some(library) = pending_library {
        package.library = Some(library);
    }
    if let Some(inventory) = inventory.as_mut()
        && let Some(mut library) = package.library.take()
    {
        let result = package
            .source_contract_payer()
            .and_then(|payer| library.prepare_request_order(inventory, payer));
        package.library = Some(library);
        result.map_err(|error| Error::at(FileId(0), 0, error))?;
    }
    facts.source_bindings = reserved;
    if let Some(Source::Client(client)) = package.source.as_deref_mut() {
        client.local_panic_handler = local_handler;
    }
    if let (Some(library), Some(inventory)) = (package.library.as_deref_mut(), inventory) {
        library.publish(inventory);
    }
    crate::resolve::stability::availability_imports::check_all(package, facts)
}

fn reserve_client_handler(
    package: &Package,
    facts: &Resolution,
    claims: &HashMap<NodeKey, Vec<Claim>>,
) -> Result<Option<Declaration>, Error> {
    let Some((&origin, attributes)) = claims.iter().next() else {
        return Ok(None);
    };
    if !claims
        .values()
        .flatten()
        .all(|claim| matches!(claim, Claim::PanicHandler))
    {
        return Err(Error::unlocated(
            "compiler bindings require an explicit source-core provider",
        ));
    }
    if claims.len() != 1 || attributes.len() != 1 {
        return Err(Error::unlocated(
            "multiple panic handler definitions or attributes",
        ));
    }
    let (index, actual) = facts
        .definitions
        .iter()
        .enumerate()
        .find(|(_, definition)| {
            definition.node == Some(origin)
                && super::role_attributes::primary(
                    package,
                    origin,
                    definition.kind,
                    definition.namespace,
                    Some(attributes),
                )
        })
        .ok_or_else(|| {
            error(
                package,
                origin,
                "panic handler requires an actual indexed definition",
            )
        })?;
    let definition = DefId(u32::try_from(index).map_err(|_| {
        error(
            package,
            origin,
            "panic handler definition exceeds its arena",
        )
    })?);
    if facts.definitions.iter().any(|owner| {
        matches!(owner.kind, DefKind::Trait | DefKind::SelfType)
            && owner.members == Some(actual.scope)
    }) {
        return Err(error(
            package,
            origin,
            "panic handler must be a free function",
        ));
    }
    let declaration = Declaration {
        definition,
        parent: None,
        origin,
    };
    super::panic_claims::validate_handler(
        package,
        declaration,
        facts.foreign_owners.contains_key(&definition),
    )?;
    Ok(Some(declaration))
}

fn reserve_all(
    package: &Package,
    facts: &Resolution,
    claims: &HashMap<NodeKey, Vec<Claim>>,
) -> Result<Option<Box<Reservations>>, Error> {
    let Some(source) = package.source_core() else {
        if !claims.is_empty() {
            return Err(Error::at(
                FileId(0),
                0,
                "compiler bindings require an explicit source-core provider",
            ));
        }
        return Ok(None);
    };
    require_source_identity_space(facts)?;
    let mut reserved = Reservations {
        provider: source.provider.clone(),
        root: *facts
            .module_scopes
            .first()
            .ok_or_else(|| Error::at(FileId(0), 0, "missing source crate root"))?,
        languages: [None; LangItem::ALL.len()],
        intrinsics: HashMap::default(),
        denied_implementations: HashSet::default(),
        header_attributes: [HeaderAttributes::EMPTY; LangItem::ALL.len()],
        diagnostics: [None; 35],
        extra_diagnostics: None,
        steps: 0,
    };
    reserve_declarations(package, facts, claims, source, &mut reserved)?;
    super::try_claims::enum_variants(package, facts, &mut reserved)?;
    Ok(Some(Box::new(reserved)))
}
fn require_source_identity_space(facts: &Resolution) -> Result<(), Error> {
    if facts.source_bindings.is_some() {
        return Err(Error::at(
            FileId(0),
            0,
            "source bindings were already reserved",
        ));
    }
    if !facts.builtin_traits.bootstrap_absent()
        || crate::support::library_types::LibraryType::ALL
            .into_iter()
            .any(|kind| facts.library_types.get(kind).is_some())
        || facts.intrinsics.iter().next().is_some()
        || facts.drop_trait().is_some()
        || !facts.macro_prelude.is_empty()
    {
        return Err(Error::at(
            FileId(0),
            0,
            "source bindings cannot share bootstrap identities",
        ));
    }
    Ok(())
}
fn reserve_declarations(
    package: &Package,
    facts: &Resolution,
    claims: &HashMap<NodeKey, Vec<Claim>>,
    source: &SourceCore,
    reserved: &mut Reservations,
) -> Result<(), Error> {
    let parents = parents(package, facts);
    let mut claimed = HashSet::default();
    for (index, definition) in facts.definitions.iter().enumerate() {
        reserved.steps += 1;
        let Some(key) = definition.node else {
            continue;
        };
        if !super::role_attributes::primary(
            package,
            key,
            definition.kind,
            definition.namespace,
            claims.get(&key).map(Vec::as_slice),
        ) {
            continue;
        }
        let id = DefId(
            u32::try_from(index)
                .map_err(|_| Error::at(key.file, 0, "source definition space exhausted"))?,
        );
        prototype(package, facts, key, id, claims.get(&key))?;
        let Some(claims) = claims.get(&key) else {
            continue;
        };
        claimed.insert(key);
        let declaration = Declaration {
            definition: id,
            parent: parents.get(&definition.scope).copied(),
            origin: key,
        };
        let mut language = false;
        for claim in claims {
            reserved.steps += 1;
            if matches!(claim, Claim::Language(_)) && std::mem::replace(&mut language, true) {
                return Err(error(
                    package,
                    key,
                    "multiple lang attributes on one declaration",
                ));
            }
            reserve(
                package,
                facts,
                source,
                reserved,
                declaration,
                *claim,
                facts.foreign_owners.contains_key(&id),
            )?;
        }
        super::role_attributes::validate(package, source, reserved, declaration, claims)?;
        super::annotations::validate(package, source, reserved, declaration, claims)?;
    }
    if claims.keys().any(|key| !claimed.contains(key)) {
        return Err(Error::at(
            FileId(0),
            0,
            "source binding requires an indexed declaration owner",
        ));
    }
    Ok(())
}

fn reserve(
    package: &Package,
    facts: &Resolution,
    source: &SourceCore,
    reserved: &mut Reservations,
    declaration: Declaration,
    claim: Claim,
    foreign: bool,
) -> Result<(), Error> {
    let error = |message| {
        Error::at(
            declaration.origin.file,
            package
                .unit(declaration.origin.file)
                .configured
                .ast
                .node(declaration.origin.node)
                .span
                .start,
            message,
        )
    };
    match claim {
        // Builtin claims were checked by their facade; the remaining complete
        // claims are validated below independently of attribute order.
        Claim::BuiltinMacro(_)
        | Claim::Header(_)
        | Claim::TrivialFieldReads
        | Claim::NonNullDocumentation
        | Claim::NeverNullLint
        | Claim::DiagnosticItem(_) => {}
        Claim::DenyImplementations => {
            if !source.features.has(Feature::RustcAttributes) {
                return Err(error("implementation restriction requires rustc_attrs"));
            }
            let unit = package.unit(declaration.origin.file);
            let Kind::Item(index) = unit.configured.ast.node(declaration.origin.node).kind else {
                return Err(error("implementation restriction requires a trait owner"));
            };
            if !matches!(
                unit.configured.ast.items[index as usize].kind,
                ItemKind::Trait { .. }
            ) {
                return Err(error(
                    "implementation restriction requires a trait declaration",
                ));
            }
            reserved
                .denied_implementations
                .insert(declaration.definition);
        }
        Claim::Language(kind) => {
            reserve_language(package, facts, source, reserved, declaration, kind, foreign)?;
        }
        Claim::PanicHandler => {
            super::panic_claims::validate_handler(package, declaration, foreign)?;
            if reserved.languages[LangItem::PanicImpl.index()]
                .replace(declaration)
                .is_some()
            {
                return Err(error("duplicate source panic handler"));
            }
        }
        Claim::Intrinsic => {
            if !source.features.has(Feature::Intrinsics)
                || !source.features.has(Feature::RustcAttributes)
            {
                return Err(error("intrinsic binding requires explicit source features"));
            }
            let unit = package.unit(declaration.origin.file);
            let Kind::Item(index) = unit.configured.ast.node(declaration.origin.node).kind else {
                return Err(error("intrinsic binding has no item owner"));
            };
            let item = unit.configured.ast.items[index as usize];
            if !matches!(item.kind, ItemKind::Function { .. }) {
                return Err(error("intrinsic binding requires a function"));
            }
            if declaration.parent.is_some() {
                return Err(error("intrinsic binding requires a module function"));
            }
            let span = item
                .name
                .ok_or_else(|| error("intrinsic function has no name"))?;
            let spelling = unit
                .spelling(span)
                .map_err(|e| Error::at(declaration.origin.file, e.offset, e.message))?;
            let kind = SourceIntrinsic::from_name(spelling)
                .ok_or_else(|| error("unsupported source intrinsic"))?;
            if reserved
                .intrinsics
                .insert(
                    declaration.definition,
                    IntrinsicDeclaration { declaration, kind },
                )
                .is_some()
            {
                return Err(error("duplicate intrinsic binding on one declaration"));
            }
        }
    }
    Ok(())
}

fn reserve_language(
    package: &Package,
    facts: &Resolution,
    source: &SourceCore,
    reserved: &mut Reservations,
    declaration: Declaration,
    kind: LangItem,
    foreign: bool,
) -> Result<(), Error> {
    if !source.features.has(Feature::LangItems) {
        return Err(error(
            package,
            declaration.origin,
            "lang requires its explicit source feature",
        ));
    }
    if kind == LangItem::SliceLen {
        let function = &package.unit(declaration.origin.file).configured.ast;
        let parent = declaration.parent.and_then(|parent| {
            facts
                .definitions
                .get(parent.0 as usize)
                .and_then(|d| d.node)
        });
        let inherent = parent.is_some_and(|parent| {
            let ast = &package.unit(parent.file).configured.ast;
            matches!(ast.node(parent.node).kind, Kind::Item(index)
                if matches!(ast.items[index as usize].kind, ItemKind::Impl { trait_path: None, .. }))
        });
        if !inherent
            || !matches!(function.node(declaration.origin.node).kind,
            Kind::Item(index) if matches!(function.items[index as usize].kind, ItemKind::Function { .. }))
        {
            return Err(error(
                package,
                declaration.origin,
                "slice_len_fn requires an actual inherent method",
            ));
        }
        // GenericRequirement::None imposes no count, receiver or spelling rule.
    }
    super::lang_claims::validate(package, facts, declaration, kind, foreign)?;
    super::panic_claims::validate(package, declaration, kind)?;
    super::pointee_claims::validate(package, declaration, kind)?;
    super::wrapper_claims::validate(package, declaration, kind)?;
    super::range_claims::validate(package, facts, declaration, kind)?;
    super::try_claims::validate(package, facts, declaration, kind)?;
    // Weak foreign declarations never own the defining handler's slot.
    if kind == LangItem::PanicImpl && foreign {
        return Ok(());
    }
    if reserved.languages[kind.index()]
        .replace(declaration)
        .is_some()
    {
        return Err(error(
            package,
            declaration.origin,
            "duplicate source language item",
        ));
    }
    Ok(())
}

fn prototype(
    package: &Package,
    facts: &Resolution,
    key: NodeKey,
    definition: DefId,
    claims: Option<&Vec<Claim>>,
) -> Result<(), Error> {
    let unit = package.unit(key.file);
    let Kind::Item(index) = unit.configured.ast.node(key.node).kind else {
        return Ok(());
    };
    if matches!(
        unit.configured.ast.items[index as usize].kind,
        ItemKind::Function { body: None, .. }
    ) && !facts.foreign_owners.contains_key(&definition)
        && facts.scopes[facts.definitions[definition.0 as usize].scope.0 as usize]
            .trait_access
            .is_none()
        && !claims
            .is_some_and(|claims| claims.iter().any(|claim| matches!(claim, Claim::Intrinsic)))
    {
        return Err(Error::at(
            key.file,
            unit.configured.ast.node(key.node).span.start,
            "function requires a definition or an enabled source intrinsic binding",
        ));
    }
    Ok(())
}

fn parents(package: &Package, facts: &Resolution) -> HashMap<ScopeId, DefId> {
    facts
        .definitions
        .iter()
        .enumerate()
        .filter_map(|(index, definition)| {
            let key = definition.node?;
            if !super::role_attributes::primary(
                package,
                key,
                definition.kind,
                definition.namespace,
                None,
            ) || !matches!(definition.kind, DefKind::Trait | DefKind::SelfType)
            {
                return None;
            }
            Some((definition.members?, DefId(u32::try_from(index).ok()?)))
        })
        .collect()
}

struct ClaimSources<'a> {
    package: &'a Package,
    facts: &'a Resolution,
    values: Option<&'a crate::resolve::expansion::metavalues::Values>,
}

fn claims(
    package: &Package,
    facts: &Resolution,
    library: &mut Option<crate::resolve::stability::Draft<'_>>,
    extra: &mut super::diagnostic_extras::Draft<'_>,
    values: Option<&crate::resolve::expansion::metavalues::Values>,
) -> Result<HashMap<NodeKey, Vec<Claim>>, Error> {
    let sources = ClaimSources {
        package,
        facts,
        values,
    };
    let mut result: HashMap<NodeKey, Vec<Claim>> = HashMap::default();
    for (file, unit) in package.units.iter().enumerate() {
        let file = FileId(
            u32::try_from(file)
                .map_err(|_| Error::at(FileId(0), 0, "source file space exhausted"))?,
        );
        for owner in unit.configured.owners.iter().filter(|o| o.enabled) {
            owner_claims(&sources, library, extra, file, owner, &mut result)?;
        }
    }
    Ok(result)
}

fn owner_claims(
    sources: &ClaimSources<'_>,
    library: &mut Option<crate::resolve::stability::Draft<'_>>,
    extra: &mut super::diagnostic_extras::Draft<'_>,
    file: FileId,
    owner: &crate::expand::crate_syntax::Owner,
    result: &mut HashMap<NodeKey, Vec<Claim>>,
) -> Result<(), Error> {
    let (package, facts) = (sources.package, sources.facts);
    let unit = package.unit(file);
    let mut node = owner.node;
    while let Kind::Attributed { value, .. } = unit.configured.ast.node(node).kind {
        node = value;
    }
    let key = NodeKey { file, node };
    let attribute_owner = NodeKey {
        file,
        node: owner.node,
    };
    let header = super::panic_contracts::checked(package, attribute_owner)?;
    let contract = header
        .as_ref()
        .map(super::panic_contracts::CheckedHeader::summary);
    record_builtin_claim(result, key, contract.and_then(|c| c.builtin));
    let mut transparency = false;
    let mut diagnostic_seen = false;
    let mut compatibility = None;
    for (index, attribute, forest) in unit.retained_indexed_attributes(owner.attributes.clone()) {
        if crate::resolve::index::unavailable_macros::collect_transparency(
            package,
            unit,
            key,
            attribute,
            forest,
            &mut transparency,
        )? {
            continue;
        }
        let allowance = header
            .as_ref()
            .map(|header| header.allowance_at(index, attribute))
            .transpose()?
            .flatten();
        if crate::resolve::stability::collect_compatibility(
            package.library.as_deref(),
            library,
            unit,
            key,
            attribute,
            forest,
            &mut compatibility,
        )? {
            continue;
        }
        if crate::resolve::stability::fn_allowances::collect(
            package,
            library,
            attribute_owner,
            index,
            attribute,
            forest,
        )? {
            continue;
        }
        if crate::resolve::stability::collect_removed(
            package,
            library,
            attribute_owner,
            attribute,
            forest,
        )? {
            continue;
        }
        if crate::resolve::stability::collect(
            package.library.as_deref(),
            library,
            unit,
            key,
            attribute,
            forest,
            allowance,
        )? {
            continue;
        }
        if attribute.name(forest, unit.source.text()) == Some("rustc_diagnostic_item") {
            if diagnostic_seen {
                return Err(Error::at(
                    file,
                    attribute.span.start,
                    "multiple diagnostic item attributes",
                ));
            }
            diagnostic_seen = true;
            if let Some(known) = extra.collect(package, facts, key, attribute, forest)? {
                result
                    .entry(key)
                    .or_default()
                    .push(Claim::DiagnosticItem(known));
            }
            continue;
        }
        if let Some(claim) = attribute_claim(sources, key, attribute, forest)? {
            result.entry(key).or_default().push(claim);
        }
    }
    crate::resolve::stability::finish_compatibility(library, key, compatibility)?;
    Ok(())
}

fn record_builtin_claim(
    claims: &mut HashMap<NodeKey, Vec<Claim>>,
    key: NodeKey,
    builtin: Option<crate::expand::builtin::Builtin>,
) {
    if let Some(role) = builtin {
        claims
            .entry(key)
            .or_default()
            .push(Claim::BuiltinMacro(role));
    }
}

/// Decode one declaration claim after its complete macro/stability header was checked.
fn attribute_claim(
    sources: &ClaimSources<'_>,
    key: NodeKey,
    attribute: Attribute,
    forest: &Forest,
) -> Result<Option<Claim>, Error> {
    let (file, unit) = (key.file, sources.package.unit(key.file));
    let error = |message| Error::at(file, attribute.span.start, message);
    let name = attribute.name(forest, unit.source.text());
    if let Some(claim) = name
        .map(|name| super::role_attributes::claim(name, attribute.input))
        .transpose()
        .map_err(error)?
        .flatten()
    {
        // These ordinary declaration policies have semantic owner producers.
        // A provider also retains its existing role view; an ordinary crate
        // must not acquire a source-provider requirement merely by using them.
        if sources.package.source_core().is_none()
            && matches!(
                claim,
                Claim::Header(
                    HeaderAttribute::Fundamental
                        | HeaderAttribute::Specialization
                        | HeaderAttribute::DynIncompatible
                )
            )
        {
            return Ok(None);
        }
        return Ok(Some(claim));
    }
    let claim = match name {
        Some("lang") => match language_claim(sources, key, attribute, forest)? {
            Some(claim) => claim,
            None => return Ok(None),
        },
        Some("panic_handler") => {
            if attribute.input != Input::Empty || attribute.unsafe_wrapper {
                return Err(error("panic_handler requires a word attribute"));
            }
            Claim::PanicHandler
        }
        Some("rustc_intrinsic") => {
            if attribute.input != Input::Empty {
                return Err(error("rustc_intrinsic requires no arguments"));
            }
            Claim::Intrinsic
        }
        Some("rustc_deny_explicit_impl") => {
            if attribute.input != Input::Empty {
                return Err(error("rustc_deny_explicit_impl requires no arguments"));
            }
            Claim::DenyImplementations
        }
        _ => return Ok(None),
    };
    Ok(Some(claim))
}

/// Resolve a `lang` attribute to its registered role.
fn language_claim(
    sources: &ClaimSources<'_>,
    key: NodeKey,
    attribute: Attribute,
    forest: &Forest,
) -> Result<Option<Claim>, Error> {
    let error = |message| Error::at(key.file, attribute.span.start, message);
    if attribute.unsafe_wrapper {
        return Err(error("language identity cannot use an unsafe wrapper"));
    }
    let unit = sources.package.unit(key.file);
    let bytes = if let Some(root) = sources
        .values
        .map(|values| values.completed(sources.package, key, attribute))
        .transpose()?
        .flatten()
    {
        let Kind::Literal(index) = unit.configured.ast.node(root).kind else {
            return Err(error("lang requires one string literal"));
        };
        let crate::literal::Value::String(bytes) = unit
            .literal(index)
            .map_err(|e| Error::at(key.file, e.offset, e.message))?
        else {
            return Err(error("lang requires one string literal"));
        };
        bytes
    } else {
        language_string(unit, key.file, attribute, forest)?
    };
    let name =
        std::str::from_utf8(&bytes).map_err(|_| error("language item name requires UTF-8"))?;
    if let Some(role) = LangItem::from_name(name) {
        return Ok(Some(Claim::Language(role)));
    }
    Err(error("unsupported source language item"))
}

fn language_string<'a>(
    unit: &'a Unit,
    file: FileId,
    attribute: Attribute,
    forest: &Forest,
) -> Result<std::borrow::Cow<'a, [u8]>, Error> {
    let error = |message| Error::at(file, attribute.span.start, message);
    let Input::Equals(range) = attribute.input else {
        return Err(error("lang requires a string literal"));
    };
    if range.end != range.start + 1 {
        return Err(error("lang requires one string literal"));
    }
    let token = forest
        .token(range.start)
        .ok_or_else(|| error("lang requires a string literal"))?;
    let Some(crate::literal::Value::String(bytes)) =
        crate::literal::interpret(unit.source.text(), token)
            .map_err(|e| Error::at(file, e.offset, e.message))?
    else {
        return Err(error("lang requires a string literal"));
    };
    Ok(bytes)
}

pub(super) fn error(package: &Package, key: NodeKey, message: &'static str) -> Error {
    Error::at(
        key.file,
        package
            .unit(key.file)
            .configured
            .ast
            .node(key.node)
            .span
            .start,
        message,
    )
}
