//! The existing owner/declaration pass records positive source completion.
use super::{ContractKnowledge, ContractOrigin, HeaderAttributeView, Ledger, SourceImage};
use crate::{
    resolve::{
        expansion::Report,
        lint_policy::producer::OwnerReads,
        model::{DefId, DefKind},
        package::Error,
        unit::NodeKey,
    },
    sema::model::Declarations,
    support::{bindings::LangItem, hash::HashMap, retained},
    syntax::{ast::Kind, item::ItemKind, token_tree::TreeKind},
};
use std::cell::Cell;

#[path = "tracking.rs"]
mod tracking;
pub(in crate::sema) use tracking::{consume_tracking, inherit_tracking};
mod internal_constness;
pub(in crate::sema) use internal_constness::{consume_const_panic, consume_inherited_overflow};
mod deprecated_safe;
mod implicit_receivers;
pub(in crate::sema) use deprecated_safe::consume as consume_deprecated_safe_2024;
pub(in crate::sema) use implicit_receivers::{
    consume_no_implicit_autorefs, consume_pointer_lint, consume_query_instability,
};
mod comptime;
mod legacy_indices;
pub(in crate::sema) use legacy_indices::consume as consume_legacy_indices;
mod bodyless_targets;
mod nonconst_members;
pub(in crate::sema) use bodyless_targets::{
    bind as bind_cold_prototype, capture as capture_cold_prototype,
};
pub(in crate::sema) use nonconst_members::consume as consume_nonconst_member;
mod definition_policy;
mod incoherent_targets;
pub(in crate::sema) use definition_policy::{
    consume as consume_declaration_policy, forced_dyn_policy, fundamental_policy,
};
pub(super) mod skipped_traits;
pub(in crate::sema) use incoherent_targets::consume as consume_incoherent_target;
pub(in crate::sema) use skipped_traits::consume as consume_skipped_dispatch;
pub(super) mod optimization;
pub(in crate::sema) use optimization::consume as consume_optimization;
mod lowering_account;
#[cfg(test)]
pub(crate) use lowering_account::lowering_costs;
mod promotability;
pub(in crate::sema) use comptime::consume as consume_comptime;
pub(in crate::sema) use promotability::consume as consume_promotable;
pub(super) use promotability::query as query_promotable;

struct Header {
    tracking: tracking::Tracking,
    source: SourceImage,
    owners: Vec<Owner>,
    promises: Option<Box<Promises>>,
}
#[derive(Default)]
struct Promises {
    stops_unwind: bool,
    promotable: Option<promotability::Marker>,
    comptime: Option<comptime::Marker>,
    member: Option<nonconst_members::Choice>,
    incoherent: Option<incoherent_targets::Marker>,
    legacy: Option<Box<legacy_indices::Marker>>,
    dispatch: Option<Box<skipped_traits::Marker>>,
    optimization: Option<Box<optimization::Marker>>,
    policy: Option<Box<definition_policy::Marker>>,
    deprecated_safe_2024: Option<Box<deprecated_safe::Marker>>,
}
struct Owner {
    key: NodeKey,
    syntax: Kind,
    effects: std::ops::Range<usize>,
    /// This row passed its one check against the header's source image; a
    /// later query reads it as plain fields. It occupies the row's padding.
    checked: Cell<bool>,
}
#[derive(Default)]
pub(super) struct Headers {
    declarations: HashMap<NodeKey, Header>,
    definitions: HashMap<DefId, NodeKey>,
    complete: bool,
    comptime_complete: bool,
    has_special_calls: bool,
    first_incoherent_target: Option<DefId>,
    first_skipped_trait: Option<DefId>,
    first_optimization: Option<NodeKey>,
    first_policy: Option<DefId>,
    first_deprecated_safe_2024: Option<NodeKey>,
    bytes: Cell<usize>,
    pub(super) steps: Cell<usize>,
    bound: InputBound,
    /// Lowering's own account, opened once when lowering begins. Payments and
    /// header queries made after that point charge it; header rows still pay
    /// this header account.
    lowering: Option<lowering_account::Account>,
}
/// Header producer work units per authenticated input-graph element. Sized
/// from the LIB-193 attribution in `docs/parallel/lib193-header-budget.md`:
/// original core uses 0.33 and the densest linear payer (first validation of
/// an attribute literal) at most 13 per spelled byte. Never raise it to absorb
/// repeated or superlinear work.
const WORK_PER_INPUT: usize = 16;
/// Attempted header storage bytes per input-graph element: original core uses
/// 6 and dense minimal target-feature functions about 49.
const BYTES_PER_INPUT: usize = 128;
/// Attempted bytes per written `Bound` or associated `Constraint` node. Outside
/// a source core or client, projected-bound staging charges this ledger, not
/// source retention. Its genuinely linear cost (maps, task vectors and boxed
/// runs) measured about 2,250 bytes per written bound and 1,710 per node of
/// nested associated bindings, far above `BYTES_PER_INPUT` per element.
const BYTES_PER_STAGED_BOUND: usize = 4096;
/// The local header ledger's linear bound, snapshotted once from the checked
/// crate's own input graph before any charge. It is not a resource profile
/// limit and grants no language, API or metadata permission.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::sema) struct InputBound {
    work: usize,
    bytes: usize,
}
impl InputBound {
    /// Header work and storage per input-graph element, plus the written
    /// bounds an ordinary crate's staging charges here.
    pub(in crate::sema) fn of(report: &Report) -> Self {
        let (elements, staged) = input_graph(report);
        Self {
            work: elements.saturating_mul(WORK_PER_INPUT),
            bytes: retained::sum([
                elements.saturating_mul(BYTES_PER_INPUT),
                staged.saturating_mul(BYTES_PER_STAGED_BOUND),
            ]),
        }
    }
    const fn exceeded(self, steps: usize, bytes: usize) -> bool {
        steps > self.work || bytes > self.bytes
    }
}
/// The checked crate's input-graph elements: definitions plus every unit's
/// owners, attribute effects, AST nodes, AST edges, retained attribute token
/// trees and the bytes those tokens spell. Outside a source core or client it
/// also counts the written bounds projected-bound staging charges.
fn input_graph(report: &Report) -> (usize, usize) {
    let staging =
        report.package.source_core().is_none() && report.package.source_client().is_none();
    let mut elements = report.resolution.definitions.len();
    let mut staged = 0;
    for unit in &report.package.units {
        let syntax = &unit.configured;
        let counts = [
            elements,
            syntax.owners.len(),
            syntax.effects.len(),
            syntax.ast.nodes.len(),
            syntax.ast.edges.len(),
        ];
        let trees = syntax
            .ast
            .attributes
            .iter()
            .flat_map(|capture| capture.forest.nodes())
            .map(|tree| {
                // A group spells nothing itself; its children are counted.
                let spelled = match tree.kind {
                    TreeKind::Token(_) => tree.span.end.saturating_sub(tree.span.start),
                    TreeKind::Doc { body, .. } => body.end.saturating_sub(body.start),
                    TreeKind::Group { .. } => 0,
                };
                1 + spelled as usize
            });
        elements = retained::sum(counts.into_iter().chain(trees));
        if staging {
            let bounds = syntax
                .ast
                .nodes
                .iter()
                .filter(|node| matches!(node.kind, Kind::Bound { .. } | Kind::Constraint { .. }))
                .count();
            staged = retained::sum([staged, bounds]);
        }
    }
    (elements, staged)
}
#[cfg(test)]
pub(crate) const fn source_contract_bound(facts: &Declarations) -> (usize, usize) {
    (facts.header_bound.work, facts.header_bound.bytes)
}
pub(in crate::sema) fn has_comptime_headers(facts: &Declarations) -> bool {
    facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .is_some_and(|headers| !headers.local.declarations.is_empty())
}
/// The crate's header ledger, created with its local input-graph bound by
/// whichever producer needs it first. The imported contract ingest may run
/// before any local header is observed; it must not leave the local half with
/// an empty bound that every later local query would exceed.
pub(super) fn bounded_ledger(facts: &mut Declarations) -> &mut Ledger {
    let bound = facts.header_bound;
    let comptime_complete = facts.local_comptime_collected;
    facts
        .must_use_contracts
        .get_or_insert_default()
        .headers
        .get_or_insert_with(|| {
            Box::new(Ledger {
                local: Headers {
                    comptime_complete,
                    bound,
                    ..Headers::default()
                },
                imported: None,
            })
        })
}
fn ledger(facts: &mut Declarations, bytes: usize) -> Result<&mut Ledger, Error> {
    let ledger = bounded_ledger(facts);
    ledger
        .local
        .steps
        .set(ledger.local.steps.get().saturating_add(1));
    ledger
        .local
        .bytes
        .set(ledger.local.bytes.get().saturating_add(bytes));
    if ledger
        .local
        .bound
        .exceeded(ledger.local.steps.get(), ledger.local.bytes.get())
    {
        return Err(Error::unlocated(
            "source header attribute producer exceeds storage budget",
        ));
    }
    Ok(ledger)
}
pub(in crate::sema) fn observe_owner(
    report: &Report,
    facts: &mut Declarations,
    owner: NodeKey,
    declaration: NodeKey,
) -> Result<(), Error> {
    observe_selected_owner(report, facts, owner, declaration, false)
}
fn observe_selected_owner(
    report: &Report,
    facts: &mut Declarations,
    owner: NodeKey,
    declaration: NodeKey,
    force: bool,
) -> Result<(), Error> {
    if report.package.source_core().is_none() && !report.package.bootstrap_metadata() && !force {
        return Ok(());
    }
    if !admitted(report, declaration) && !force {
        reserve_source_contracts(facts, 5, 0)?;
        if !retained_role_site(report, declaration) {
            return Ok(());
        }
    }
    let (new_header, growth) = owner_reservation(facts, declaration);
    let headers = &mut ledger(facts, growth.bytes)?.local;
    charge_query(headers, growth.work)?;
    if new_header {
        headers
            .declarations
            .try_reserve(1)
            .map_err(|_| Error::at(owner.file, 0, "source header row allocation failed"))?;
    }
    let unit = report.package.unit(declaration.file);
    let header = headers
        .declarations
        .entry(declaration)
        .or_insert_with(|| Header {
            tracking: tracking::Tracking::Untracked,
            source: SourceImage::capture(unit, declaration.node),
            owners: Vec::new(),
            promises: None,
        });
    let index = unit
        .owner_indices
        .get(owner.node.get() as usize)
        .copied()
        .flatten()
        .ok_or_else(|| Error::at(owner.file, 0, "source header owner was not configured"))?;
    let configured = &unit.configured.owners[index.get() as usize - 1];
    if header.owners.capacity() == 0 {
        // Almost every declaration has one configured owner. Avoid the ordinary
        // Vec push minimum of four wide Owner records for that common case.
        header.owners.try_reserve_exact(1)
    } else {
        header.owners.try_reserve(1)
    }
    .map_err(|_| Error::at(owner.file, 0, "source header owner allocation failed"))?;
    header.owners.push(Owner {
        key: owner,
        syntax: unit.configured.ast.node(owner.node).kind,
        effects: configured.attributes.clone(),
        checked: Cell::new(false),
    });
    Ok(())
}

/// Four slots per new key prepay the existing conservative map growth bound.
/// Header values live inside those slots; occupied rows own no second Header.
fn owner_reservation(facts: &Declarations, key: NodeKey) -> (bool, retained::Growth) {
    let row = facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .and_then(|ledger| ledger.local.declarations.get(&key));
    let mut growth = row.filter(|row| row.owners.capacity() != 0).map_or(
        retained::Growth {
            bytes: size_of::<Owner>(),
            work: 0,
        },
        |row| retained::Growth::vector::<Owner>(row.owners.len(), row.owners.capacity(), 1),
    );
    if row.is_none() {
        growth.bytes = growth
            .bytes
            .saturating_add(retained::new_map::<NodeKey, Header>(1));
        growth.work = growth.work.saturating_add(4);
    }
    (row.is_none(), growth)
}
fn definition_reservation(
    facts: &Declarations,
    definition: DefId,
    key: NodeKey,
) -> (bool, bool, retained::Growth) {
    let headers = facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .map(|ledger| &ledger.local);
    let new_header = headers.is_none_or(|headers| !headers.declarations.contains_key(&key));
    let new_definition =
        headers.is_none_or(|headers| !headers.definitions.contains_key(&definition));
    let mut growth = retained::Growth::default();
    if new_header {
        growth.bytes = retained::new_map::<NodeKey, Header>(1);
        growth.work = 4;
    }
    if new_definition {
        growth.bytes = growth
            .bytes
            .saturating_add(retained::new_map::<DefId, NodeKey>(1));
        growth.work = growth.work.saturating_add(4);
    }
    (new_header, new_definition, growth)
}

pub(in crate::sema) fn bind_definition(
    report: &Report,
    facts: &mut Declarations,
    definition: DefId,
    declaration: NodeKey,
) -> Result<(), Error> {
    let actual = report
        .resolution
        .definitions
        .get(definition.0 as usize)
        .ok_or_else(|| Error::unlocated("source header definition is unknown"))?;
    if matches!(report.package.unit(declaration.file).configured.ast.node(declaration.node).kind,
        Kind::Item(index) if matches!(report.package.unit(declaration.file).configured.ast.items[index as usize].kind,ItemKind::Struct { .. } | ItemKind::Union { .. }))
        && actual.kind != DefKind::Struct
    {
        return Ok(());
    }
    let member = nonconst_members::is_trait_member(facts, definition);
    if (!admitted(report, declaration)
        && !incoherent_targets::marked(facts, declaration)
        && !definition_policy::marked(facts, declaration))
        || (report.package.source_core().is_none()
            && !report.package.bootstrap_metadata()
            && !member
            && !facts
                .must_use_contracts
                .as_deref()
                .and_then(|owner| owner.headers.as_deref())
                .is_some_and(|ledger| ledger.local.declarations.contains_key(&declaration)))
    {
        return Ok(());
    }
    let (new_header, new_definition, growth) =
        definition_reservation(facts, definition, declaration);
    let headers = &mut ledger(facts, growth.bytes)?.local;
    charge_query(headers, growth.work)?;
    if new_header {
        headers
            .declarations
            .try_reserve(1)
            .map_err(|_| Error::at(declaration.file, 0, "source header row allocation failed"))?;
    }
    if new_definition {
        headers.definitions.try_reserve(1).map_err(|_| {
            Error::at(
                declaration.file,
                0,
                "source header binding allocation failed",
            )
        })?;
    }
    let unit = report.package.unit(declaration.file);
    headers
        .declarations
        .entry(declaration)
        .or_insert_with(|| Header {
            tracking: tracking::Tracking::Untracked,
            source: SourceImage::capture(unit, declaration.node),
            owners: Vec::new(),
            promises: None,
        });
    if headers
        .definitions
        .insert(definition, declaration)
        .is_some()
    {
        return Err(Error::at(
            declaration.file,
            0,
            "duplicate source header completion identity",
        ));
    }
    incoherent_targets::bind(report, facts, definition, declaration)?;
    skipped_traits::bind(report, facts, definition, declaration)?;
    optimization::bind(report, facts, definition, declaration)?;
    definition_policy::bind(report, facts, definition, declaration)?;
    if !admitted(report, declaration) || actual.kind == DefKind::Struct {
        return Ok(());
    }
    tracking::validate_intrinsic_annotations(report, facts, definition, declaration)?;
    deprecated_safe::bind(report, facts, definition, declaration)?;
    promotability::bind(report, facts, definition, declaration)?;
    comptime::bind(report, facts, definition, declaration)?;
    nonconst_members::bind(report, facts, definition, declaration)?;
    legacy_indices::bind(report, facts, definition, declaration)
}
pub(in crate::sema) fn finish(report: &Report, facts: &mut Declarations) -> Result<(), Error> {
    if report.package.source_core().is_some()
        || report.package.source_client().is_some()
        || report.package.bootstrap_metadata()
    {
        ledger(facts, 0)?.local.complete = true;
    }
    if let Some(headers) = facts
        .must_use_contracts
        .as_deref_mut()
        .and_then(|owner| owner.headers.as_deref_mut())
    {
        headers.local.comptime_complete = true;
    }
    facts.local_comptime_collected = true;
    Ok(())
}
fn admitted(report: &Report, key: NodeKey) -> bool {
    let unit = report.package.unit(key.file);
    unit.include_context.is_none()
        && matches!(unit.configured.ast.node(key.node).kind,
        Kind::Item(index) if matches!(unit.configured.ast.items[index as usize].kind,
            ItemKind::Function { .. } | ItemKind::Trait { .. } | ItemKind::Struct { .. } | ItemKind::Union { .. }))
}
pub(super) fn query<'a>(
    facts: &'a Declarations,
    report: &Report,
    definition: DefId,
) -> Result<HeaderAttributeView<'a>, Error> {
    let actual = &report.resolution.definitions[definition.0 as usize];
    let key = actual
        .node
        .ok_or_else(|| Error::unlocated("source header lost its declaration"))?;
    let headers = facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .map(|ledger| &ledger.local);
    if let Some(headers) = headers {
        headers.steps.set(headers.steps.get().saturating_add(1));
        if headers.bound.exceeded(headers.steps.get(), 0) {
            return Err(Error::at(
                key.file,
                0,
                "source header contract query work exceeds its input-graph bound",
            ));
        }
    }
    let unit = report
        .package
        .units
        .get(key.file.0 as usize)
        .ok_or_else(|| Error::at(key.file, 0, "source header completion lost its file"))?;
    let node = unit
        .configured
        .ast
        .nodes
        .get(key.node.get() as usize)
        .ok_or_else(|| Error::at(key.file, 0, "source header completion lost its node"))?;
    let origin = ContractOrigin::source_site(key, key, node.span);
    let Some(header) = headers
        .filter(|headers| headers.complete)
        .and_then(|headers| {
            headers
                .definitions
                .get(&definition)
                .filter(|node| **node == key)
                .and_then(|_| headers.declarations.get(&key))
        })
    else {
        return Ok(HeaderAttributeView {
            origin,
            must_use: ContractKnowledge::Unknown,
            inline: ContractKnowledge::Unknown,
            optimization: ContractKnowledge::Unknown,
            imported_promotable: ContractKnowledge::Unknown,
            imported_pointer_lint_marker: ContractKnowledge::Unknown,
            imported_final_trait_method: ContractKnowledge::Unknown,
            imported_default_impl_method: ContractKnowledge::Unknown,
        });
    };
    validate_header(report, facts, definition, key, header)?;
    let must_use = facts.must_use_contract(report, definition)?.map_or(
        ContractKnowledge::KnownAbsent,
        ContractKnowledge::KnownPresent,
    );
    let inline = facts
        .inline_hint_for_definition(report, definition)?
        .map_or(
            ContractKnowledge::KnownAbsent,
            ContractKnowledge::KnownPresent,
        );
    let optimization = if actual.kind != DefKind::Function
        || !headers.is_some_and(|local| local.comptime_complete)
    {
        ContractKnowledge::Unknown
    } else if header
        .promises
        .as_deref()
        .is_some_and(|row| row.optimization.is_some())
    {
        match facts.source_optimization(report, definition)? {
            ContractKnowledge::Unknown => ContractKnowledge::Unknown,
            ContractKnowledge::KnownAbsent => ContractKnowledge::KnownAbsent,
            ContractKnowledge::KnownPresent(view) => {
                ContractKnowledge::KnownPresent(view.preference)
            }
        }
    } else {
        ContractKnowledge::KnownAbsent
    };
    Ok(HeaderAttributeView {
        origin,
        must_use,
        inline,
        optimization,
        imported_promotable: ContractKnowledge::Unknown,
        imported_pointer_lint_marker: ContractKnowledge::Unknown,
        imported_final_trait_method: ContractKnowledge::Unknown,
        imported_default_impl_method: ContractKnowledge::Unknown,
    })
}

fn validate_header(
    report: &Report,
    facts: &Declarations,
    definition: DefId,
    key: NodeKey,
    header: &Header,
) -> Result<(), Error> {
    validate_header_with(report, facts, definition, key, header, None)
}
fn validate_header_with(
    report: &Report,
    facts: &Declarations,
    definition: DefId,
    key: NodeKey,
    header: &Header,
    reads: Option<&mut OwnerReads<'_>>,
) -> Result<(), Error> {
    if !admitted(report, key) {
        return Err(Error::at(
            key.file,
            0,
            "source header completion incarnation changed",
        ));
    }
    validate_source_with(facts, report, key, header, reads)?;
    match report.resolution.definitions[definition.0 as usize].kind {
        DefKind::Function => {
            // An absent declaration header is an unprepared prerequisite: demand
            // it before querying. Only a header of another declaration changed.
            let Some(header) = facts
                .declaration_header(definition)
                .map_err(Error::unlocated)?
            else {
                return Err(Error::at(
                    key.file,
                    0,
                    "source attribute query requires its prepared function declaration header",
                ));
            };
            if header.declaration.source() != Some(key) {
                return Err(Error::at(
                    key.file,
                    0,
                    "source attribute header changed its semantic function",
                ));
            }
        }
        DefKind::Struct => {
            let item = crate::types::ItemId(definition.0);
            if facts.aggregates.get(item).is_none_or(|aggregate| {
                !matches!(
                    aggregate.kind,
                    crate::types::aggregate::Kind::Struct
                        | crate::types::aggregate::Kind::Union
                        | crate::types::aggregate::Kind::PhantomData
                )
            }) || !matches!(facts.definitions.get(definition.0 as usize).copied().flatten().and_then(|ty|facts.types.kind(ty)),Some(crate::types::Kind::Adt(owner,_)) if owner == item)
            {
                return Err(Error::at(
                    key.file,
                    0,
                    "source nominal attribute header changed its completed aggregate or canonical definition",
                ));
            }
        }
        DefKind::Trait => {
            if facts
                .generics
                .traits
                .as_deref()
                .and_then(|traits| traits.header(crate::types::ItemId(definition.0)))
                .is_none()
            {
                return Err(Error::at(
                    key.file,
                    0,
                    "source attribute header has no completed semantic trait",
                ));
            }
        }
        _ => {
            return Err(Error::at(
                key.file,
                0,
                "source attribute query requires an actual function, trait or struct",
            ));
        }
    }
    Ok(())
}

/// Local role consumers share the existing source-header producer budget.
pub(in crate::sema) fn reserve_source_contracts(
    facts: &mut Declarations,
    steps: usize,
    bytes: usize,
) -> Result<(), Error> {
    let headers = &ledger(facts, bytes)?.local;
    charge_query(headers, steps)
}
pub(in crate::sema) fn charge_source_contract_query(
    facts: &Declarations,
    steps: usize,
) -> Result<(), Error> {
    let headers = facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .map(|ledger| &ledger.local)
        .ok_or_else(|| Error::unlocated("source contract query lacks its producer budget"))?;
    charge_query(headers, steps)
}

#[cfg(test)]
pub(crate) fn source_contract_costs(facts: &Declarations) -> (usize, usize) {
    facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .map_or((0, 0), |ledger| {
            (ledger.local.steps.get(), ledger.local.bytes.get())
        })
}

/// Counted semantic producers retain against the same already authenticated
/// local owner. This adapter cannot create a ledger or borrow imported budgets.
pub(in crate::sema) fn charge_source_retention(
    facts: &Declarations,
    steps: usize,
    bytes: usize,
) -> Result<(), Error> {
    source_payments(facts.must_use_contracts.as_deref())?
        .charge(steps, bytes)
        .map_err(Error::unlocated)
}

/// Select the same existing source or ordinary accounting owner without creating one.
pub(in crate::sema) fn caller_payments(
    contracts: Option<&crate::sema::must_use::Contracts>,
    source: bool,
) -> Result<Payments<'_>, Error> {
    if source {
        return source_payments(contracts);
    }
    let headers = contracts
        .and_then(|owner| owner.headers.as_deref())
        .map(|ledger| &ledger.local)
        .ok_or_else(|| Error::unlocated("attribute retention lacks its actual producer budget"))?;
    Ok(Payments(headers))
}

/// Preserve ordinary attribute accounting for callers that do not request source readiness.
pub(in crate::sema) fn charge_attribute_retention(
    facts: &Declarations,
    steps: usize,
    bytes: usize,
) -> Result<(), Error> {
    caller_payments(facts.must_use_contracts.as_deref(), false)?
        .charge(steps, bytes)
        .map_err(Error::unlocated)
}

/// A disjoint accounting borrow, not permission to read or publish a header.
pub(crate) struct Payments<'a>(&'a Headers);
pub(in crate::sema) fn source_payments(
    contracts: Option<&crate::sema::must_use::Contracts>,
) -> Result<Payments<'_>, Error> {
    let headers = contracts
        .and_then(|owner| owner.headers.as_deref())
        .filter(|ledger| ledger.local.complete)
        .map(|ledger| &ledger.local)
        .ok_or_else(|| Error::unlocated("source retention lacks its completed local producer"))?;
    let payments = Payments(headers);
    payments.charge(1, 0).map_err(Error::unlocated)?;
    Ok(payments)
}
impl Payments<'_> {
    /// Charge the header account, or lowering's own account once it is open.
    pub(crate) fn charge(&self, steps: usize, bytes: usize) -> Result<(), &'static str> {
        if let Some(lowering) = &self.0.lowering {
            return lowering.charge(steps, bytes);
        }
        self.0.steps.set(self.0.steps.get().saturating_add(steps));
        self.0.bytes.set(self.0.bytes.get().saturating_add(bytes));
        if self
            .0
            .bound
            .exceeded(self.0.steps.get(), self.0.bytes.get())
        {
            return Err("source contract work or retention exceeds its input-graph bound");
        }
        Ok(())
    }
}
/// Header queries charge the header account, or lowering's once it is open:
/// a query lowering asks is lowering's work.
fn charge_query(headers: &Headers, steps: usize) -> Result<(), Error> {
    if let Some(lowering) = &headers.lowering {
        return lowering.charge(steps, 0).map_err(Error::unlocated);
    }
    headers.steps.set(headers.steps.get().saturating_add(steps));
    if headers.bound.exceeded(headers.steps.get(), 0) {
        return Err(Error::unlocated(
            "source header contract query work exceeds its input-graph bound",
        ));
    }
    Ok(())
}

/// Read this actual source declaration's retained tool metadata at intrinsic completion.
/// This is neither absent attribute knowledge nor any API/const/body permission.
pub(in crate::sema) fn intrinsic_fallback_is_spec(
    facts: &Declarations,
    report: &Report,
    definition: DefId,
) -> Result<bool, Error> {
    charge_source_contract_query(facts, 1)?;
    let declaration = report
        .resolution
        .definitions
        .get(definition.0 as usize)
        .filter(|d| d.kind == DefKind::Function)
        .and_then(|d| d.node)
        .ok_or_else(|| {
            Error::unlocated("intrinsic fallback requires its actual source function")
        })?;
    let header = facts
        .must_use_contracts
        .as_deref()
        .and_then(|c| c.headers.as_deref())
        .and_then(|l| l.local.declarations.get(&declaration))
        .ok_or_else(|| {
            Error::unlocated("intrinsic fallback lacks its retained declaration owner")
        })?;
    validate_source(facts, report, declaration, header)?;
    let unit = report.package.unit(declaration.file);
    let mut found = false;
    for owner in &header.owners {
        charge_source_contract_query(facts, owner.effects.len())?;
        for (attribute, forest) in unit.retained_attributes(owner.effects.clone()) {
            let start = attribute.path.start;
            if attribute.path.end == start + 3
                && forest.name(unit.source.text(), start) == Some("miri")
                && forest.punctuation(start + 1, crate::lex::token::Punctuation::ColonColon)
                && forest.name(unit.source.text(), start + 2) == Some("intrinsic_fallback_is_spec")
                && (attribute.input != crate::syntax::attribute::Input::Empty
                    || attribute.unsafe_wrapper
                    || std::mem::replace(&mut found, true))
            {
                return Err(Error::at(
                    declaration.file,
                    attribute.span.start,
                    "duplicate or malformed intrinsic fallback specification",
                ));
            }
        }
    }
    Ok(found)
}

/// Reuse the genuine completed header's image witness without widening admission.
pub(in crate::sema) fn completed_source_image(
    facts: &Declarations,
    report: &Report,
    definition: DefId,
) -> Result<SourceImage, Error> {
    let view = query(facts, report, definition)?;
    if matches!(view.must_use, ContractKnowledge::Unknown)
        || matches!(view.inline, ContractKnowledge::Unknown)
    {
        return Err(Error::unlocated(
            "source role requires its positive completed header",
        ));
    }
    let site = view
        .origin
        .source()
        .ok_or_else(|| Error::unlocated("source role has no local header origin"))?;
    facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .and_then(|ledger| ledger.local.declarations.get(&site.declaration))
        .map(|header| header.source.clone())
        .ok_or_else(|| Error::unlocated("source role lost its completed header witness"))
}

fn validate_source(
    facts: &Declarations,
    report: &Report,
    key: NodeKey,
    header: &Header,
) -> Result<(), Error> {
    validate_source_with(facts, report, key, header, None)
}
fn validate_source_with(
    facts: &Declarations,
    report: &Report,
    key: NodeKey,
    header: &Header,
    reads: Option<&mut OwnerReads<'_>>,
) -> Result<(), Error> {
    let mut reads = reads.filter(|reads| std::ptr::eq(reads.report(), report));
    let unit = report.package.unit(key.file);
    if !header.source.current(unit, key.node)
        || unit.configured.active.get(key.node.get() as usize) != Some(&true)
    {
        return Err(Error::at(
            key.file,
            0,
            "source header completion incarnation changed",
        ));
    }
    // Each owner of one incarnation is checked once; repeating that is the
    // self-check of an already authenticated row.
    let repeat = crate::support::sealed::self_check();
    if !repeat && header.owners.iter().all(|owner| owner.checked.get()) {
        return Ok(());
    }
    charge_source_contract_query(facts, header.owners.len())?;
    for owner in &header.owners {
        if !repeat && owner.checked.get() {
            continue;
        }
        let actual = unit
            .owner_indices
            .get(owner.key.node.get() as usize)
            .copied()
            .flatten()
            .and_then(|index| unit.configured.owners.get(index.get() as usize - 1));
        if actual.is_none_or(|actual| {
            !actual.enabled || actual.node != owner.key.node || actual.attributes != owner.effects
        }) || unit
            .configured
            .ast
            .nodes
            .get(owner.key.node.get() as usize)
            .is_none_or(|node| node.kind != owner.syntax)
        {
            return Err(Error::at(
                owner.key.file,
                0,
                "source header configured owner changed",
            ));
        }
        if !owner.effects.is_empty() {
            if let Some(reads) = reads.as_deref_mut() {
                reads.validate_owner(owner.key).map_err(Error::from)?;
            } else {
                report
                    .lint_producer()
                    .ok_or_else(|| {
                        Error::at(owner.key.file, 0, "source header owner has no producer")
                    })?
                    .validate_owner(&report.package, owner.key)
                    .map_err(Error::from)?;
            }
        }
        owner.checked.set(true);
    }
    Ok(())
}
fn retained_role_site(report: &Report, key: NodeKey) -> bool {
    report
        .resolution
        .source_bindings
        .as_deref()
        .is_some_and(|reserved| {
            [
                LangItem::PointeeTrait,
                LangItem::MetadataType,
                LangItem::DiscriminantKind,
                LangItem::DiscriminantType,
                LangItem::DynMetadata,
                LangItem::FieldRepresentingType,
                LangItem::Field,
                LangItem::FieldBase,
                LangItem::FieldType,
                LangItem::FieldOffset,
                LangItem::ControlFlowContinue,
                LangItem::ControlFlowBreak,
                LangItem::Option,
                LangItem::OptionSome,
                LangItem::OptionNone,
                LangItem::RangeMin,
                LangItem::RangeMax,
            ]
            .into_iter()
            .any(|role| {
                reserved
                    .language(role)
                    .is_some_and(|declaration| declaration.origin == key)
            })
        })
}
/// Associated/nominal role witnesses do not enter attribute completion admission.
pub(in crate::sema) fn role_source_image(
    facts: &Declarations,
    report: &Report,
    declaration: crate::resolve::bindings::Declaration,
) -> Result<SourceImage, Error> {
    charge_source_contract_query(facts, 4)?;
    let actual = report
        .resolution
        .definitions
        .get(declaration.definition.0 as usize)
        .ok_or_else(|| Error::unlocated("source Pointee role lost its actual definition"))?;
    let authenticated = report
        .resolution
        .source_bindings
        .as_deref()
        .is_some_and(|reserved| {
            [
                (LangItem::PointeeTrait, DefKind::Trait),
                (LangItem::MetadataType, DefKind::TypeAlias),
                (LangItem::DiscriminantKind, DefKind::Trait),
                (LangItem::DiscriminantType, DefKind::TypeAlias),
                (LangItem::DynMetadata, DefKind::Struct),
                (LangItem::RangeMin, DefKind::Const),
                (LangItem::RangeMax, DefKind::Const),
                (LangItem::Option, DefKind::Enum),
                (LangItem::FieldRepresentingType, DefKind::Struct),
                (LangItem::Field, DefKind::Trait),
                (LangItem::FieldBase, DefKind::TypeAlias),
                (LangItem::FieldType, DefKind::TypeAlias),
                (LangItem::FieldOffset, DefKind::Const),
            ]
            .into_iter()
            .any(|(role, kind)| reserved.language(role) == Some(declaration) && actual.kind == kind)
        });
    if actual.node != Some(declaration.origin) || !authenticated {
        return Err(Error::unlocated(
            "source Pointee witness has a different actual definition, role or kind",
        ));
    }
    let header = facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .filter(|ledger| ledger.local.complete)
        .and_then(|ledger| ledger.local.declarations.get(&declaration.origin))
        .ok_or_else(|| Error::unlocated("source Pointee role lacks its retained owner witness"))?;
    validate_source(facts, report, declaration.origin, header)?;
    Ok(header.source.clone())
}

/// Variant-role evidence shares the existing configured-owner/image producer.
/// It never completes a function/trait attribute contract for this variant.
pub(in crate::sema) fn require_protocol_variant(
    facts: &Declarations,
    report: &Report,
    declaration: crate::resolve::bindings::Declaration,
    role: LangItem,
) -> Result<(), Error> {
    charge_source_contract_query(facts, 3)?;
    let actual = report
        .resolution
        .definitions
        .get(declaration.definition.0 as usize)
        .ok_or_else(|| Error::unlocated("source control-flow variant lost its definition"))?;
    let reserved = report
        .resolution
        .source_bindings
        .as_deref()
        .ok_or_else(|| Error::unlocated("source control-flow variant lost its provider"))?;
    if actual.kind != DefKind::Variant
        || actual.namespace != crate::resolve::model::Namespace::Value
        || actual.node != Some(declaration.origin)
        || !matches!(
            role,
            LangItem::ControlFlowContinue
                | LangItem::ControlFlowBreak
                | LangItem::OptionSome
                | LangItem::OptionNone
        )
        || reserved.language(role) != Some(declaration)
    {
        return Err(Error::unlocated(
            "source control-flow variant changed its actual role or kind",
        ));
    }
    let header = facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .filter(|ledger| ledger.local.complete)
        .and_then(|ledger| ledger.local.declarations.get(&declaration.origin))
        .ok_or_else(|| {
            Error::unlocated("source control-flow variant lacks its retained owner witness")
        })?;
    validate_source(facts, report, declaration.origin, header)
}

/// Replay an already Report-authenticated source seal while the declaration
/// owner holds that Report immutably. This cannot inspect a different Report.
pub(in crate::sema) fn require_recorded_pointee_image(
    facts: &Declarations,
    declaration: crate::resolve::bindings::Declaration,
    expected: &SourceImage,
) -> Result<(), Error> {
    charge_source_contract_query(facts, 1)?;
    let actual = facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .filter(|ledger| ledger.local.complete)
        .and_then(|ledger| ledger.local.declarations.get(&declaration.origin))
        .ok_or_else(|| Error::unlocated("source Pointee lost its recorded image witness"))?;
    if !expected.same(&actual.source) {
        return Err(Error::unlocated(
            "source Pointee recorded image belongs to another incarnation",
        ));
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::sema) fn source_contract_storage(
    facts: &Declarations,
) -> Option<(usize, usize, usize, usize, usize, usize)> {
    let headers = &facts
        .must_use_contracts
        .as_deref()?
        .headers
        .as_deref()?
        .local;
    Some((
        headers.steps.get(),
        headers.bytes.get(),
        headers.declarations.len(),
        headers.declarations.capacity(),
        headers
            .declarations
            .values()
            .map(|header| header.owners.capacity())
            .sum(),
        size_of::<Header>(),
    ))
}

/// Read the actual checked local owners; absence never authenticates an import.
pub(in crate::sema) fn marker_trait(
    facts: &Declarations,
    report: &Report,
    definition: DefId,
) -> Result<bool, Error> {
    let key = report
        .resolution
        .definitions
        .get(definition.0 as usize)
        .filter(|definition| definition.kind == DefKind::Trait)
        .and_then(|definition| definition.node)
        .ok_or_else(|| Error::unlocated("marker query requires an actual source trait"))?;
    let header = facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .filter(|ledger| ledger.local.complete)
        .and_then(|ledger| ledger.local.declarations.get(&key))
        .ok_or_else(|| Error::unlocated("marker query lacks its completed source header"))?;
    validate_header(report, facts, definition, key, header)?;
    let unit = report.package.unit(key.file);
    for owner in &header.owners {
        charge_source_contract_query(facts, owner.effects.len())?;
        for (attribute, forest) in unit.retained_attributes(owner.effects.clone()) {
            if attribute.name(forest, unit.source.text()) == Some("marker") {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
pub(in crate::sema) fn attribute_storage(facts: &Declarations) -> Option<[usize; 7]> {
    let ledger = facts.must_use_contracts.as_deref()?.headers.as_deref()?;
    Some([
        size_of::<Ledger>(),
        size_of::<Headers>(),
        ledger.local.bytes.get(),
        ledger.local.steps.get(),
        usize::from(ledger.local.complete),
        ledger.local.declarations.capacity(),
        ledger.local.definitions.capacity(),
    ])
}

#[cfg(test)]
#[path = "../../../tests/invariants/ledger_capacity.rs"]
mod capacity_tests;
