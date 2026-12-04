//! Actual source wrapper declarations publish separate drop and pointer policies.
use crate::{
    resolve::{bindings::Declaration, expansion::Report, model::DefKind, package::Error},
    sema::model::Declarations,
    support::bindings::LangItem,
    syntax::{ast::Kind as Syntax, item::ItemKind},
    types::{
        ItemId, Kind,
        aggregate::{self, FieldDestruction, SharedMutation},
    },
};
fn nominal_kind(role: LangItem) -> aggregate::Kind {
    match role {
        LangItem::MaybeUninit => aggregate::Kind::Union,
        LangItem::CVoid => aggregate::Kind::Enum,
        _ => aggregate::Kind::Struct,
    }
}
fn claim(
    report: &Report,
    facts: &Declarations,
    item: ItemId,
    role: LangItem,
) -> Result<Option<Declaration>, Error> {
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return Ok(None);
    };
    let Some(declaration) = catalog.language(role).filter(|d| d.definition.0 == item.0) else {
        return Ok(None);
    };
    let error = |message| Declarations::error(report, declaration.origin, message);
    crate::sema::header_attributes::charge_source_contract_query(facts, 4)?;
    catalog.require_provider_report(report).map_err(error)?;
    let actual = report
        .resolution
        .definitions
        .get(item.0 as usize)
        .ok_or_else(|| error("source wrapper lost its actual definition"))?;
    let ast = &report.package.unit(declaration.origin.file).configured.ast;
    let Syntax::Item(index) = ast.node(declaration.origin.node).kind else {
        return Err(error("source wrapper lost its actual item"));
    };
    let written = ast.items[index as usize];
    let shape = if role == LangItem::CVoid {
        actual.kind == DefKind::Enum && matches!(written.kind, ItemKind::Enum { .. })
    } else if role == LangItem::MaybeUninit {
        actual.kind == DefKind::Struct && matches!(written.kind, ItemKind::Union { .. })
    } else if matches!(
        role,
        LangItem::Pin | LangItem::UnsafeCell | LangItem::UnsafePinned | LangItem::VaList
    ) {
        // The pinned declaration profile imposes no additional generic arity,
        // field or representation rule. Actual consumers validate their inputs.
        actual.kind == DefKind::Struct && matches!(written.kind, ItemKind::Struct { .. })
    } else {
        actual.kind == DefKind::Struct
            && matches!(written.kind, ItemKind::Struct { .. })
            && ast.list(written.generics).len() == 1
    };
    if !shape || actual.node != Some(declaration.origin) {
        return Err(error(
            "source wrapper changed its actual structure or generic arity",
        ));
    }
    Ok(Some(declaration))
}
/// Authenticate and pay for interior storage before the real shape is published.
/// Trait implementations, unique borrows and field destruction remain ordinary.
pub(in crate::sema) fn shared_mutation(
    report: &Report,
    facts: &mut Declarations,
    item: ItemId,
) -> Result<SharedMutation, Error> {
    if claim(report, facts, item, LangItem::UnsafeCell)?.is_none()
        && claim(report, facts, item, LangItem::UnsafePinned)?.is_none()
    {
        return Ok(SharedMutation::Ordinary);
    }
    let growth = facts.aggregates.shared_mutation_growth(item);
    crate::sema::header_attributes::reserve_source_contracts(facts, 1 + growth.work, growth.bytes)?;
    Ok(SharedMutation::Interior)
}
/// Called after the real field templates are installed, before drop/union queries.
pub(in crate::sema) fn register(
    report: &Report,
    facts: &mut Declarations,
    item: ItemId,
) -> Result<(), Error> {
    for role in LangItem::NOMINAL_WRAPPERS {
        let Some(declaration) = claim(report, facts, item, role)? else {
            continue;
        };
        let error = |message| Declarations::error(report, declaration.origin, message);
        if facts
            .aggregates
            .get(item)
            .is_none_or(|shape| shape.kind != nominal_kind(role))
        {
            return Err(error(
                "source wrapper requires its completed structure fields",
            ));
        }
        if matches!(
            role,
            LangItem::MaybeUninit
                | LangItem::Pin
                | LangItem::UnsafePinned
                | LangItem::VaList
                | LangItem::CVoid
        ) {
            // Union storage already suppresses unselected fields. Pin retains
            // ordinary field destruction; identity grants no API/Copy permission.
            continue;
        }
        let growth = facts.aggregates.nominal_policy_growth(item);
        crate::sema::header_attributes::reserve_source_contracts(
            facts,
            1 + growth.work,
            growth.bytes,
        )?;
        match role {
            LangItem::ManuallyDrop => facts.aggregates.suppress_destruction(item),
            LangItem::MaybeDangling => facts.aggregates.permit_dangling_pointers(item),
            LangItem::UnsafeCell => facts.aggregates.force_invariant_contents(item),
            _ => Err("invalid source wrapper role"),
        }
        .map_err(error)?;
    }
    Ok(())
}
/// Role completion is distinct from constructors, fields and executable bodies.
pub(in crate::sema) fn complete(report: &Report, facts: &mut Declarations) -> Result<(), Error> {
    for role in LangItem::NOMINAL_WRAPPERS {
        let Some(declaration) = facts
            .source_bindings
            .as_deref()
            .and_then(|c| c.language(role))
        else {
            continue;
        };
        let item = ItemId(declaration.definition.0);
        let error = |message| Declarations::error(report, declaration.origin, message);
        claim(report, facts, item, role)?
            .ok_or_else(|| error("source wrapper claim disappeared"))?;
        if !matches!(facts.definitions.get(item.0 as usize).copied().flatten().and_then(|ty|facts.types.kind(ty)),Some(Kind::Adt(owner,_)) if owner==item)
            || !facts
                .generics
                .nominal_contracts
                .contains(&declaration.definition)
            || facts
                .aggregates
                .get(item)
                .is_none_or(|d| d.kind != nominal_kind(role))
            || match role {
                LangItem::ManuallyDrop => {
                    facts.aggregates.destruction(item) != Some(FieldDestruction::Never)
                }
                LangItem::MaybeDangling => {
                    facts.aggregates.permits_dangling_pointers(item) != Some(true)
                }
                LangItem::MaybeUninit | LangItem::Pin | LangItem::VaList | LangItem::CVoid => false,
                LangItem::UnsafeCell => {
                    facts.aggregates.shared_mutation(item) != Some(SharedMutation::Interior)
                        || !facts.aggregates.invariant_contents(item)
                }
                LangItem::UnsafePinned => {
                    facts.aggregates.shared_mutation(item) != Some(SharedMutation::Interior)
                }
                _ => true,
            }
        {
            return Err(error(
                "source wrapper requires its actual completed nominal policy",
            ));
        }
        if !super::roles::nominal_completed(report, facts, role, declaration)? {
            super::roles::complete_nominal(facts, role, declaration)?;
        }
    }
    Ok(())
}

/// Recheck the wrapper's canonical owner and the policy installed with its shape.
pub(super) fn imported(
    facts: &Declarations,
    declaration: super::Role,
    role: LangItem,
    steps: &mut usize,
) -> Result<(), &'static str> {
    *steps = steps.saturating_add(5);
    let owner = declaration.definition;
    let item = ItemId(owner.0);
    if declaration.parent.is_some()
        || !facts.generics.nominal_contracts.contains(&owner)
        || !facts
            .aggregates
            .get(item)
            .is_some_and(|shape| shape.kind == nominal_kind(role))
    {
        return Err("imported storage wrapper requires its actual module-owned nominal");
    }
    let single_formal = facts
        .generics
        .parameters
        .get(&owner)
        .is_some_and(|rows| rows.len() == 1);
    let valid = match role {
        LangItem::UnsafeCell => {
            facts.aggregates.shared_mutation(item) == Some(SharedMutation::Interior)
                && facts.aggregates.invariant_contents(item)
        }
        LangItem::UnsafePinned => {
            facts.aggregates.shared_mutation(item) == Some(SharedMutation::Interior)
        }
        LangItem::ManuallyDrop => {
            single_formal && facts.aggregates.destruction(item) == Some(FieldDestruction::Never)
        }
        LangItem::MaybeDangling => {
            single_formal && facts.aggregates.permits_dangling_pointers(item) == Some(true)
        }
        LangItem::MaybeUninit => {
            facts.aggregates.destruction(item) == Some(FieldDestruction::Suppressed)
        }
        LangItem::Pin | LangItem::VaList | LangItem::CVoid => true,
        _ => false,
    };
    if !valid {
        return Err("imported storage wrapper changed its required formal or policy");
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/invariants/wrapper_rules.rs"]
mod tests;
