//! Structural owner indexes cannot mint descriptors, proof or frontend remaps.
#[path = "source_validation/ranked_variables.rs"]
mod allocation_ordinals;
#[path = "source_validation/regional_frames.rs"]
mod binder_domains;
#[path = "source_validation/lexical_forest.rs"]
mod declaration_graph;
#[path = "source_validation/domain_index.rs"]
mod domains;
#[path = "source_validation/completeness.rs"]
mod header_ledger;
#[path = "source_validation/table_storage.rs"]
mod table_storage;
#[path = "source_validation/recipe_domains.rs"]
mod type_domains;
#[path = "source_validation/unit_layout.rs"]
mod unit_layout;
use super::{DefinitionKind, ScopeIndex, SourceRows};
use crate::support::crates::{generics::Work, owner_catalog::DeclarationRef};
pub use allocation_ordinals::AllocationOrdinals;
pub use domains::{
    DomainIndex, DomainWork, InputWork, OperationPort, OriginalInputPlan, RequiredInput,
    RequiredKind,
};
pub use unit_layout::NumberingUnits;
#[cfg(test)]
#[path = "../../../../tests/invariants/numbered_units.rs"]
mod numbered_tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/transport_domains.rs"]
mod tests;

// Called only by the frozen Provided view, whose complete unit/permutation
// validation already passed. This shares the existing inverse producer.
pub(super) fn frozen_ordinals<'rows>(
    unit: &'rows super::BodyUnit,
    base: usize,
    extra: usize,
    work: &mut Work,
) -> Result<AllocationOrdinals<'rows>, &'static str> {
    allocation_ordinals::build(unit, base, extra, work)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderRef {
    Nominal(u32),
    Trait(u32),
    Implementation(u32),
    Function(u32),
    AssociatedType(u32),
    /// Version thirteen: an implementation's associated-result definition row.
    AssociatedDefinition(u32),
    /// Version thirteen: one row of an enum's variant table.
    Variant(u32),
    /// Version thirteen: a tuple or unit struct's constructor, by its
    /// struct's nominal header row. It owns no row of its own.
    Constructor(u32),
    /// Version thirteen: one row of the constant header column.
    Constant(u32),
    /// Version fourteen: one transparent type alias header.
    TypeAlias(u32),
    /// Version fourteen: one direct trait alias declaration and its inputs.
    TraitAlias(u32),
    /// Version fourteen: one exact allocation declaration.
    Static(u32),
}

pub(crate) type HeaderRows = (Vec<Option<HeaderRef>>, usize, super::bodymap::Shared);
/// One borrowed ownership/header view. Type, operation and semantic validation
/// remain separate mandatory passes; this index is not `ValidatedRows`.
pub struct HeaderIndex<'a> {
    rows: &'a SourceRows,
    headers: Vec<Option<HeaderRef>>,
    bodies: Option<std::sync::Arc<super::bodymap::Lookup>>,
    scopes: ScopeIndex<'a>,
    bytes: usize,
    peak: usize,
}
impl<'a> HeaderIndex<'a> {
    pub(crate) fn bodymap(&self) -> Option<std::sync::Arc<super::bodymap::Lookup>> {
        self.bodies.clone()
    }
    pub(crate) fn original_index(
        &self,
        body: crate::support::crates::owner_catalog::BodyRef,
    ) -> Result<usize, &'static str> {
        super::bodymap::original(self.bodies.as_deref(), body)
    }
    /// Check complete raw numbering data without constructing frontend regions,
    /// defining environments, imported identities or any paid proof.
    /// # Errors
    /// Rejects incomplete units, invalid allocation/alias relations and budgets.
    pub fn numbering(&self, work: &mut Work) -> Result<NumberingUnits<'a>, &'static str> {
        unit_layout::validate(self, work)
    }
    /// Inspect actual binder/type/application/operation ownership. This is
    /// structural data validation, not a descriptor or a semantic proof.
    /// # Errors
    /// Rejects malformed domains, missing ports and attempted budget exhaustion.
    pub fn domains<'index>(
        &'index self,
        work: &mut Work,
    ) -> Result<DomainIndex<'index, 'a>, &'static str> {
        DomainIndex::new(self, work)
    }
    /// Inspect version-nine caller-applied method goals with complete root mapping.
    /// This remains structural data and supplies no selected implementation proof.
    /// # Errors
    /// Rejects malformed applications, changed owners and attempted budget exhaustion.
    pub fn conversion_domains<'index>(
        &'index self,
        work: &mut Work,
    ) -> Result<DomainIndex<'index, 'a>, &'static str> {
        self.profile_domains(super::Profile::Source2024ModuleConversions, None, work)
    }
    /// Inspect version-thirteen bodies, whose snapshot uses may cross a
    /// branching body when each one follows its evaluation in its own block.
    /// # Errors
    /// Rejects malformed applications, changed owners and attempted budget exhaustion.
    pub fn body_domains<'index>(
        &'index self,
        work: &mut Work,
    ) -> Result<DomainIndex<'index, 'a>, &'static str> {
        self.profile_domains(super::Profile::Source2024ModuleBodies, None, work)
    }
    pub(super) fn profile_domains<'index>(
        &'index self,
        profile: super::Profile,
        attributes: Option<&'index super::HeaderAttributeColumns>,
        work: &mut Work,
    ) -> Result<DomainIndex<'index, 'a>, &'static str> {
        DomainIndex::new_profile(self, profile, attributes, work)
    }
    /// Index the complete original declaration/header/body association once.
    /// # Errors
    /// Rejects malformed ownership/coverage and aggregate storage/work limits.
    pub fn new(
        rows: &'a SourceRows,
        base_bytes: usize,
        work: &mut Work,
    ) -> Result<Self, &'static str> {
        let budget = table_storage::preflight(rows, base_bytes, work)?;
        let definitions = declaration_graph::validate(rows, work)?;
        let (headers, bodies) = header_ledger::validate(rows, work)?;
        let static_peak = super::statics::validate(rows, &headers, budget.scope_base, work)?;
        let scopes = ScopeIndex::new(rows, &definitions, budget.scope_base, work)?;
        super::nominal_contracts::scopes(rows, &scopes, work)?;
        for header in &rows.traits {
            scopes.complete_slots(header.scope, work)?;
            scopes.complete_slots(header.self_definition, work)?;
            if scopes.parent(header.scope, work)? != Some(header.self_definition) {
                return Err("source trait scope inherited from another actual Self declaration");
            }
        }
        for header in &rows.implementations {
            let slots = scopes.complete_slots(header.scope, work)?;
            if header.provenance == super::ImplProvenance::CorePrimitiveInherent
                && matches!(
                    rows.types.get(header.self_type.0 as usize),
                    Some(
                        super::Type::Scalar(_)
                            | super::Type::F16
                            | super::Type::F128
                            | super::Type::Str
                            | super::Type::Never
                    )
                )
                && slots != 0
            {
                return Err("source Core primitive inherent owner changed its generic scope");
            }
        }
        for header in &rows.functions {
            scopes.complete_slots(header.scope, work)?;
            let mut parent = header.parent;
            if let Some(lexical) = header.lexical_generated_parent(&rows.declarations)
                && scopes.complete_slots(lexical, work)? != 0
            {
                let slots = scopes.declared_slots(header.scope, work)?;
                if slots.start != slots.end {
                    return Err(
                        "source anonymous generated constructor cannot declare its own slots",
                    );
                }
                parent = Some(lexical);
            }
            if scopes.parent(header.scope, work)? != parent {
                return Err(
                    "source function generic inheritance differs from its actual associated owner",
                );
            }
        }
        let body_bytes = bodies.as_deref().map_or(0, super::bodymap::Lookup::bytes);
        let bytes = budget
            .rows
            .saturating_add(size_of::<Self>())
            .saturating_add(body_bytes)
            .saturating_add(
                headers
                    .capacity()
                    .saturating_mul(size_of::<Option<HeaderRef>>()),
            )
            .saturating_add(
                scopes
                    .retained_bytes()
                    .saturating_sub(size_of::<ScopeIndex<'_>>()),
            );
        Ok(Self {
            rows,
            headers,
            bodies,
            scopes,
            bytes,
            peak: budget.peak.max(static_peak),
        })
    }

    pub(super) fn into_header_rows(self) -> Result<HeaderRows, &'static str> {
        let scope_payload = self
            .scopes
            .retained_bytes()
            .saturating_sub(size_of::<ScopeIndex<'_>>());
        let indexes = size_of::<Self>()
            .saturating_add(scope_payload)
            .saturating_add(crate::support::retained::vector(&self.headers));
        let rows = self
            .bytes
            .checked_sub(indexes)
            .ok_or("source header storage decomposition is inconsistent")?;
        Ok((self.headers, rows, self.bodies))
    }

    /// # Errors
    /// Rejects unknown declarations and charges rejected lookups as well.
    pub fn header(
        &self,
        declaration: DeclarationRef,
        work: &mut Work,
    ) -> Result<Option<HeaderRef>, &'static str> {
        work.charge(1)?;
        self.headers
            .get(declaration.0 as usize)
            .copied()
            .ok_or("source header query has an unknown declaration")
    }
    pub(super) fn static_header(
        &self,
        declaration: DeclarationRef,
        work: &mut Work,
    ) -> Result<&'a super::StaticHeader, &'static str> {
        let Some(HeaderRef::Static(index)) = self.header(declaration, work)? else {
            return Err("source static place has no actual allocation declaration");
        };
        let header = self
            .rows
            .cold()
            .statics
            .as_deref()
            .and_then(|statics| statics.headers.get(index as usize))
            .ok_or("source static place has no actual allocation header")?;
        if header.declaration != declaration {
            return Err("source static place changed its actual allocation identity");
        }
        Ok(header)
    }

    #[must_use]
    pub const fn rows(&self) -> &'a SourceRows {
        self.rows
    }
    #[must_use]
    pub const fn scopes(&self) -> &ScopeIndex<'a> {
        &self.scopes
    }
    #[must_use]
    /// Combined borrowed row/base storage and this index's owned payload.
    pub const fn retained_bytes(&self) -> usize {
        self.bytes
    }
    #[must_use]
    pub const fn peak_bytes(&self) -> usize {
        self.peak
    }
}

fn declaration(
    rows: &SourceRows,
    reference: DeclarationRef,
    kind: DefinitionKind,
    work: &mut Work,
) -> Result<(), &'static str> {
    work.charge(1)?;
    if rows
        .declarations
        .get(reference.0 as usize)
        .is_none_or(|row| row.definition.kind != kind)
    {
        return Err("source header has an unknown or differently typed owner");
    }
    Ok(())
}

fn reject_foreign_value(rows: &SourceRows, root: super::TypeRef) -> Result<(), &'static str> {
    match rows.types.get(root.0 as usize) {
        Some(super::Type::Foreign(_)) => Err("source callable cannot pass a foreign type by value"),
        Some(super::Type::Dynamic(_)) => Err("source callable cannot pass a trait object by value"),
        _ => Ok(()),
    }
}
