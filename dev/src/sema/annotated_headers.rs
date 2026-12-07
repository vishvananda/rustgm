//! Checked source and canonical imported header facts share diagnostic consumers.
#[path = "header_attributes/bootstrap_owners.rs"]
mod bootstrap;
#[path = "header_attributes/metadata_contracts.rs"]
mod imported;
pub(in crate::sema) use imported::plain_function as has_plain_provided_function_policy;
#[path = "header_attributes/incarnations.rs"]
mod incarnations;
#[path = "header_attributes/declared_origins.rs"]
mod local;
pub(in crate::sema) use incarnations::SourceImage;
pub(in crate::sema) use local::has_comptime_headers;
pub(in crate::sema) use local::optimization::check_inline;
pub use local::optimization::{Optimization, OptimizationView};
pub use local::skipped_traits::{DispatchPolicy, DispatchPolicyView};
pub(in crate::sema) use local::{
    consume_comptime, consume_const_panic, consume_declaration_policy,
    consume_deprecated_safe_2024, consume_incoherent_target, consume_inherited_overflow,
    consume_legacy_indices, consume_no_implicit_autorefs, consume_nonconst_member,
    consume_optimization, consume_pointer_lint, consume_promotable, consume_query_instability,
    consume_skipped_dispatch, consume_tracking, forced_dyn_policy, fundamental_policy,
    inherit_tracking, marker_trait,
};
#[cfg(test)]
pub(crate) use local::{lowering_costs, source_contract_bound, source_contract_costs};
#[cfg(test)]
#[path = "../../tests/invariants/nodeless_owners.rs"]
mod owner_compatibility_tests;
#[cfg(test)]
#[path = "../../tests/invariants/transported_annotations.rs"]
mod tests;
use crate::{
    resolve::{
        body_origin::{DeclarationSite, ImportedDeclarationId},
        expansion::Report,
        model::DefId,
        package::Error,
        unit::NodeKey,
    },
    sema::{inlining, model::Declarations, must_use::ContractView},
    support::{
        crates::{CrateIdentity, ExternalDef, owner_catalog::DeclarationRef},
        edition::Edition,
    },
    syntax::token_tree::Span,
};

#[derive(Clone, Copy)]
pub struct SourceContractSite {
    pub owner: NodeKey,
    pub declaration: NodeKey,
    pub span: Span,
}
#[derive(Clone, Copy)]
pub struct ImportedContractSite<'a> {
    coordinate: (&'a CrateIdentity, DeclarationRef, Edition),
    declaration: ImportedDeclarationId,
    site: Option<DeclarationSite>,
    external: Option<&'a ExternalDef>,
}
impl<'a> ImportedContractSite<'a> {
    #[must_use]
    pub const fn coordinate(self) -> (&'a CrateIdentity, DeclarationRef, Edition) {
        self.coordinate
    }
    #[must_use]
    pub const fn declaration(self) -> ImportedDeclarationId {
        self.declaration
    }
    #[must_use]
    pub const fn site(self) -> Option<DeclarationSite> {
        self.site
    }
    #[must_use]
    pub const fn external_definition(self) -> Option<&'a ExternalDef> {
        self.external
    }
}
#[derive(Clone, Copy)]
enum Site<'a> {
    Source(SourceContractSite),
    Imported(ImportedContractSite<'a>),
}
/// Constructors stay inside semantic producers; a source-free origin cannot
/// masquerade as an AST owner. This view grants no execution authority.
#[derive(Clone, Copy)]
pub struct ContractOrigin<'a>(Site<'a>);
impl ContractOrigin<'_> {
    pub(in crate::sema) const fn source_site(
        owner: NodeKey,
        declaration: NodeKey,
        span: Span,
    ) -> Self {
        Self(Site::Source(SourceContractSite {
            owner,
            declaration,
            span,
        }))
    }
    #[must_use]
    pub const fn source(self) -> Option<SourceContractSite> {
        match self.0 {
            Site::Source(site) => Some(site),
            Site::Imported(_) => None,
        }
    }
}
impl<'a> ContractOrigin<'a> {
    #[must_use]
    pub const fn imported(self) -> Option<ImportedContractSite<'a>> {
        match self.0 {
            Site::Imported(site) => Some(site),
            Site::Source(_) => None,
        }
    }
}
pub enum ContractKnowledge<T> {
    Unknown,
    KnownAbsent,
    KnownPresent(T),
}
pub struct HeaderAttributeView<'a> {
    pub origin: ContractOrigin<'a>,
    pub must_use: ContractKnowledge<ContractView<'a>>,
    pub inline: ContractKnowledge<inlining::View<'a>>,
    pub optimization: ContractKnowledge<Optimization>,
    pub(crate) imported_promotable: ContractKnowledge<ContractOrigin<'a>>,
    pub(crate) imported_pointer_lint_marker: ContractKnowledge<()>,
    pub(crate) imported_final_trait_method: ContractKnowledge<()>,
    pub(crate) imported_default_impl_method: ContractKnowledge<()>,
}
#[derive(Default)]
pub(in crate::sema) struct Ledger {
    local: local::Headers,
    imported: Option<Box<imported::Headers>>,
}
impl Declarations {
    /// Promotion eligibility is separate from const execution and API permission.
    /// Legacy imported contracts do not authenticate this new declaration fact.
    pub(crate) fn promotable_contract(
        &self,
        report: &Report,
        definition: DefId,
    ) -> Result<ContractKnowledge<ContractOrigin<'_>>, Error> {
        let actual = report
            .resolution
            .definitions
            .get(definition.0 as usize)
            .ok_or_else(|| Error::unlocated("unknown promotion declaration"))?;
        if actual.kind != crate::resolve::model::DefKind::Function {
            return Ok(ContractKnowledge::Unknown);
        }
        if actual.node.is_none() && bootstrap_owner(report, definition)? {
            return Ok(ContractKnowledge::Unknown);
        }
        let view = self.header_attribute_contracts(report, definition)?;
        if actual.node.is_none() {
            return Ok(view.imported_promotable);
        }
        if matches!(view.must_use, ContractKnowledge::Unknown) {
            return Ok(ContractKnowledge::Unknown);
        }
        Ok(match local::query_promotable(self, report, definition)? {
            ContractKnowledge::Unknown => ContractKnowledge::Unknown,
            ContractKnowledge::KnownAbsent => ContractKnowledge::KnownAbsent,
            ContractKnowledge::KnownPresent(site) => {
                ContractKnowledge::KnownPresent(ContractOrigin(Site::Source(site)))
            }
        })
    }
    /// Complete header facts require positive producer state. Legacy imported
    /// rows and missing producers remain Unknown rather than checked absence.
    /// # Errors
    /// Rejects stale source incarnations, foreign catalogs and changed headers.
    pub fn header_attribute_contracts<'a>(
        &'a self,
        report: &Report,
        definition: DefId,
    ) -> Result<HeaderAttributeView<'a>, Error> {
        let actual = report
            .resolution
            .definitions
            .get(definition.0 as usize)
            .ok_or_else(|| Error::unlocated("unknown header attribute declaration"))?;
        if actual.node.is_none() {
            return imported::query(self, report, definition, actual.kind);
        }
        local::query(self, report, definition)
    }
}
pub(super) use bootstrap::owner as bootstrap_owner;
pub(super) use imported::prepare as prepare_imported;
pub(in crate::sema) use imported::{
    has_any_target_features as has_any_imported_target_features,
    has_target_features as has_imported_target_features,
    target_feature_policy as imported_target_feature_policy,
    target_feature_rows as imported_target_feature_rows,
    target_features as imported_target_features,
};
pub(super) use local::{InputBound, bind_definition, finish, observe_owner};
pub(in crate::sema) use local::{
    bind_cold_prototype, caller_payments, capture_cold_prototype, charge_attribute_retention,
    charge_source_contract_query, charge_source_retention, completed_source_image,
    intrinsic_fallback_is_spec, require_protocol_variant, require_recorded_pointee_image,
    reserve_source_contracts, role_source_image, source_payments,
};
/// The import ledger's accumulated header work, for bounded-work controls.
#[cfg(test)]
pub(crate) fn imported_header_work(facts: &Declarations) -> Option<usize> {
    facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .and_then(|ledger| ledger.imported.as_deref())
        .map(|headers| headers.work.get())
}
pub(super) fn has_imported(facts: &Declarations, definition: DefId) -> bool {
    facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .and_then(|ledger| ledger.imported.as_deref())
        .is_some_and(|headers| headers.contains(definition))
}

/// The resolver's local crate owner has no declaration node. That unsupported
/// attribute owner is distinct from an imported or missing header contract.
pub(super) fn local_crate_owner(report: &Report, definition: DefId) -> Result<bool, Error> {
    use crate::resolve::{
        model::{Access, DefKind, Namespace},
        package::ModuleId,
        unit::FileId,
    };
    if report.resolution.crate_root != Some(definition) {
        return Ok(false);
    }
    let invalid =
        || Error::unlocated("local crate attribute owner changed its canonical root identity");
    let actual = report
        .resolution
        .definitions
        .get(definition.0 as usize)
        .ok_or_else(invalid)?;
    let scope = report
        .resolution
        .module_scopes
        .first()
        .copied()
        .ok_or_else(invalid)?;
    let module = report.package.modules.first().ok_or_else(invalid)?;
    let lexical = report
        .resolution
        .scopes
        .get(scope.0 as usize)
        .ok_or_else(invalid)?;
    if actual.node.is_some()
        || actual.kind != DefKind::Module
        || actual.namespace != Namespace::Type
        || actual.access != Access::Public
        || actual.name != module.name
        || actual.scope != scope
        || actual.members != Some(scope)
        || lexical.parent.is_some()
        || lexical.module != ModuleId(0)
        || !lexical.barrier
        || !lexical.label_barrier
        || lexical.associated
        || lexical.trait_access.is_some()
        || lexical.declaration != crate::resolve::model::ScopeDeclaration::None
        || module.parent.is_some()
        || module.declaration.is_some()
        || module.file != FileId(0)
    {
        return Err(invalid());
    }
    let unit = report
        .package
        .units
        .get(module.file.0 as usize)
        .ok_or_else(invalid)?;
    if unit.include_context.is_some()
        || module.root != unit.configured.ast.root
        || unit.configured.active.get(module.root.get() as usize) != Some(&true)
    {
        return Err(invalid());
    }
    if let Some(imported) = &report.resolution.crates
        && let Some(catalog) = imported.origin_catalog().map_err(Error::unlocated)?
        && catalog
            .declaration_if_imported(definition)
            .map_err(Error::unlocated)?
            .is_some()
    {
        return Err(invalid());
    }
    Ok(true)
}

#[cfg(test)]
pub(in crate::sema) use local::source_contract_storage;

#[cfg(test)]
pub(in crate::sema) use local::attribute_storage;
