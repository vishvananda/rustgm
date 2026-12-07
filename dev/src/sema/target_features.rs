//! Target requirements are source-owned callable policy, not CPU/backend capability.
mod cpu_origins;
mod feature_sets;
mod parsing;
use crate::{
    resolve::{
        expansion::Report,
        model::{DefId, DefKind},
        package::Error,
        unit::NodeKey,
    },
    sema::{
        header_attributes::{self, SourceImage},
        model::Declarations,
    },
    support::{hash::HashMap, retained::Growth},
};
pub(crate) use feature_sets::FeatureSet;
pub(super) type Sources = HashMap<NodeKey, Contract>;
pub(super) type Functions = HashMap<DefId, Contract>;
struct Site {
    owner: NodeKey,
    effect: usize,
    capture: u32,
    attribute: crate::syntax::attribute::Attribute,
    input: Vec<(u32, crate::syntax::token_tree::Tree)>,
}
pub(super) struct Contract {
    source: NodeKey,
    image: SourceImage,
    sites: Vec<Site>,
    features: FeatureSet,
    /// The explicitly named features before implication, which version
    /// thirteen writes for an exported function.
    declared: FeatureSet,
    declared_unsafe: bool,
}
pub(super) use cpu_origins::{body_unsafe, validate_method};
pub(super) use parsing::collect;
fn pay(facts: &mut Declarations, work: usize, bytes: usize) -> Result<(), Error> {
    header_attributes::reserve_source_contracts(facts, work, bytes)
}
pub(super) fn publish(
    facts: &mut Declarations,
    sources: &mut Sources,
    key: NodeKey,
    definition: DefId,
) -> Result<(), Error> {
    let Some(row) = sources.remove(&key) else {
        return Ok(());
    };
    let rows = &facts.target_feature_functions;
    if rows.contains_key(&definition) {
        return Err(Error::unlocated(
            "duplicate target-feature function completion",
        ));
    }
    let growth = Growth::map::<DefId, Contract>(rows.len(), rows.capacity(), 1);
    pay(facts, 1 + growth.work, growth.bytes)?;
    facts
        .target_feature_functions
        .try_reserve(1)
        .map_err(|_| Error::unlocated("target-feature function allocation failed"))?;
    facts.target_feature_functions.insert(definition, row);
    Ok(())
}
/// Unknown imported policy cannot authorize contextual safety weakening. A
/// version-fourteen imported safe row supplies its declared feature closure
/// through `Policy::Imported`; older imported rows carry `declared_unsafe = true`.
pub(super) enum Policy<'a> {
    Local(Option<&'a Contract>),
    Imported(FeatureSet, bool),
    ImportedUnknown,
}
pub(super) fn query<'a>(
    report: &Report,
    facts: &'a Declarations,
    definition: DefId,
) -> Result<Policy<'a>, Error> {
    let actual = report
        .resolution
        .definitions
        .get(definition.0 as usize)
        .ok_or_else(|| Error::unlocated("unknown target-feature declaration"))?;
    if actual.kind != DefKind::Function {
        return Err(Error::unlocated(
            "target-feature policy requires a function",
        ));
    }
    let Some(header) = facts
        .declaration_header(definition)
        .map_err(Error::unlocated)?
    else {
        return Err(Error::unlocated(
            "target-feature policy lacks an actual function header",
        ));
    };
    let Some(source) = header.declaration.source() else {
        if facts.target_feature_functions.contains_key(&definition) {
            return Err(Error::unlocated(
                "local target-feature row changed to imported origin",
            ));
        }
        if let Some((features, declared_unsafe)) =
            header_attributes::imported_target_feature_policy(facts, definition)
                .map_err(Error::unlocated)?
        {
            return Ok(Policy::Imported(features, declared_unsafe));
        }
        return Ok(Policy::ImportedUnknown);
    };
    if actual.node != Some(source) {
        return Err(Error::unlocated("target-feature declaration owner changed"));
    }
    if let Some(row) = facts.target_feature_functions.get(&definition) {
        row.current(report, facts, source)?;
        return Ok(Policy::Local(Some(row)));
    }
    if report.package.source_core().is_some() {
        let view = facts.header_attribute_contracts(report, definition)?;
        if matches!(view.must_use, header_attributes::ContractKnowledge::Unknown) {
            return Err(Error::unlocated(
                "target-feature absence lacks its completed source header",
            ));
        }
    }
    Ok(Policy::Local(None))
}
/// The imported closure of a version-thirteen function row with declared
/// target features, re-proved on the consumer's installed header and resolved
/// against its own table; `None` for every other import.
pub(crate) fn imported(
    facts: &Declarations,
    definition: DefId,
) -> Result<Option<FeatureSet>, &'static str> {
    header_attributes::imported_target_features(facts, definition)
}
/// Read the configured baseline and the sealed target requirements of a body.
pub(crate) fn enabled_in_body(
    facts: &Declarations,
    definition: DefId,
    feature: &str,
) -> Result<bool, &'static str> {
    if crate::resolve::package::Package::target_features().any(|name| name == feature) {
        return Ok(true);
    }
    let enabled = if let Some(row) = facts.target_feature_functions.get(&definition) {
        Some(row.features)
    } else {
        imported(facts, definition)?
    };
    Ok(enabled.is_some_and(|features| features.contains_named(feature)))
}
pub(crate) fn imported_policy(
    facts: &Declarations,
    definition: DefId,
) -> Result<Option<(FeatureSet, bool)>, &'static str> {
    header_attributes::imported_target_feature_policy(facts, definition)
}
pub(in crate::sema) fn has_any_imported(facts: &Declarations) -> bool {
    header_attributes::has_any_imported_target_features(facts)
}
pub(in crate::sema) fn has_imported(facts: &Declarations, definition: DefId) -> bool {
    header_attributes::has_imported_target_features(facts, definition)
}
/// Every imported row with declared target features, checked once the
/// consumer's headers are installed, so a forged row on an unused function is
/// still rejected.
pub(super) fn validate_imported(facts: &Declarations) -> Result<(), Error> {
    if !crate::support::sealed::self_check() {
        return Ok(());
    }
    for &definition in header_attributes::imported_target_feature_rows(facts) {
        imported(facts, definition).map_err(Error::unlocated)?;
    }
    Ok(())
}
/// Whether a local target-feature function was written `unsafe`; its
/// canonical signature always is.
pub(super) fn declared_unsafe(facts: &Declarations, definition: DefId) -> bool {
    facts
        .target_feature_functions
        .get(&definition)
        .is_some_and(|row| row.declared_unsafe)
}
/// The declared names an exported function row writes.
pub(super) fn declared_names(
    facts: &Declarations,
    definition: DefId,
) -> Option<impl Iterator<Item = &'static str>> {
    facts
        .target_feature_functions
        .get(&definition)
        .map(|row| row.declared.names())
}
impl Contract {
    pub(super) const fn features(&self) -> FeatureSet {
        self.features
    }
    pub(super) const fn declared_unsafe(&self) -> bool {
        self.declared_unsafe
    }
}

#[cfg(test)]
#[path = "../../tests/invariants/cpu_policy.rs"]
mod tests;

/// Reached publication/execution replays the sparse retained rows, not source parsing.
pub(crate) fn authenticate(report: &Report, facts: &Declarations) -> Result<(), Error> {
    if facts.target_feature_functions.is_empty() {
        return Ok(());
    }
    header_attributes::charge_source_contract_query(
        facts,
        facts.target_feature_functions.capacity(),
    )?;
    for &definition in facts.target_feature_functions.keys() {
        if !matches!(query(report, facts, definition)?, Policy::Local(Some(_))) {
            return Err(Error::unlocated(
                "target-feature completion changed its declaration origin",
            ));
        }
    }
    Ok(())
}
