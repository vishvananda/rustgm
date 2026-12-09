//! Caller ABI policy belongs to the actual completed source header.
use super::{
    Declarations, DefId, DefKind, Error, Header, NodeKey, OwnerReads, Report, charge_query, ledger,
    validate_header_with,
};
use crate::support::{decorations::Consumer, runtime_checks::PanicStrategy};
use crate::syntax::{
    ast::Kind,
    attribute::{Attribute, Input},
    item::ItemKind,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tracking {
    Untracked,
    Explicit,
    Inherited(DefId),
    /// An untracked trait member that some implementation tracks explicitly.
    Overridden,
}
impl Tracking {
    /// Whether the declaration itself receives its caller's location.
    const fn tracked(self) -> bool {
        matches!(self, Self::Explicit | Self::Inherited(_))
    }
}

pub(in crate::sema) fn consume_tracking(
    report: &Report,
    facts: &mut Declarations,
    declaration: NodeKey,
    attribute: Attribute,
    policy: Consumer,
) -> Result<(), Error> {
    facts.reserve_must_use_source(declaration, attribute.span)?;
    let error = |message| Error::at(declaration.file, attribute.span.start, message);
    if attribute.unsafe_wrapper || attribute.input != Input::Empty {
        return Err(error(
            "caller and intrinsic const policy require word attributes",
        ));
    }
    let unit = report.package.unit(declaration.file);
    let Kind::Item(index) = unit.configured.ast.node(declaration.node).kind else {
        return Err(error(
            "caller policy requires an actual function declaration",
        ));
    };
    let ItemKind::Function { abi, flags, .. } = unit.configured.ast.items[index as usize].kind
    else {
        return Err(error("caller policy requires a function"));
    };
    if policy == Consumer::CallerTracking
        && crate::sema::declarations::callable_convention(report, declaration, abi)?.abi
            != crate::types::callable::Abi::Rust
    {
        return Err(error("track_caller requires the Rust ABI"));
    }
    if flags.asynchronous {
        return Err(error("async caller tracking is not implemented"));
    }
    if policy == Consumer::IntrinsicNoUnwind
        && crate::sema::declarations::callable_convention(report, declaration, abi)?
            .abi
            .permits_foreign_unwind()
    {
        return Err(error(
            "source nounwind requires its checked abort or non-unwinding ABI",
        ));
    }
    if report.package.source_core().is_none() {
        return Err(error(
            "ordinary caller tracking requires a checked source header",
        ));
    }
    if policy != Consumer::CallerTracking {
        if !report.package.requested_internal_attributes() {
            return Err(error("intrinsic policy requires rustc_attrs"));
        }
        if policy == Consumer::IntrinsicNoUnwind
            && report.package.panic_strategy() == PanicStrategy::Unwind
        {
            retain_unwind_boundary(facts, declaration)?;
        }
        // The source intrinsic producer checks the actual attributed declaration;
        // this marker alone cannot turn an ordinary function into an intrinsic.
        return Ok(());
    }
    let header = ledger(facts, 0)?
        .local
        .declarations
        .get_mut(&declaration)
        .ok_or_else(|| error("caller policy lacks its actual retained source header"))?;
    header.tracking = Tracking::Explicit;
    Ok(())
}

fn retain_unwind_boundary(facts: &mut Declarations, declaration: NodeKey) -> Result<(), Error> {
    let bytes = usize::from(
        unwind_headers(facts)
            .and_then(|headers| headers.declarations.get(&declaration))
            .is_some_and(|header| header.promises.is_none()),
    ) * size_of::<super::Promises>();
    let headers = &mut ledger(facts, bytes)?.local;
    let header = headers.declarations.get_mut(&declaration).ok_or_else(|| {
        Error::at(
            declaration.file,
            0,
            "unwind policy lacks its actual source header",
        )
    })?;
    header.promises.get_or_insert_default().stops_unwind = true;
    Ok(())
}

fn unwind_headers(facts: &Declarations) -> Option<&super::Headers> {
    Some(
        &facts
            .must_use_contracts
            .as_deref()?
            .headers
            .as_deref()?
            .local,
    )
}

#[cfg(test)]
#[path = "../../../tests/invariants/aborting_source.rs"]
mod abort_tests;

fn caller_payments<'a>(
    contracts: Option<&'a crate::sema::must_use::Contracts>,
    catalog: Option<&crate::sema::compiler_items::Catalog>,
) -> Result<super::Payments<'a>, Error> {
    let provider = catalog.is_some_and(|catalog| !catalog.uses_imported_roles());
    super::caller_payments(contracts, provider)
}

impl Declarations {
    pub(crate) fn stops_unwind(&self, definition: DefId) -> bool {
        let Some(headers) = unwind_headers(self) else {
            return false;
        };
        headers
            .definitions
            .get(&definition)
            .and_then(|declaration| headers.declarations.get(declaration))
            .and_then(|header| header.promises.as_deref())
            .is_some_and(|promises| promises.stops_unwind)
    }
    pub(crate) fn charge_caller_inputs(
        &self,
        work: usize,
        bytes: usize,
    ) -> Result<(), &'static str> {
        caller_payments(
            self.must_use_contracts.as_deref(),
            self.source_bindings.as_deref(),
        )
        .map_err(|_| "caller inputs exceed source work/storage budget")?
        .charge(work, bytes)
        .map_err(|_| "caller inputs exceed source work/storage budget")
    }

    /// Begin lowering's own account on this crate's ledger. Caller inputs paid
    /// after this point charge lowering's input-proportional bound.
    /// # Errors
    /// Rejects a report whose input graph differs from the declarations' own.
    pub(crate) fn open_lowering_account(&mut self, report: &Report) -> Result<(), &'static str> {
        super::lowering_account::open(report, self)
    }

    /// Pay retained lowering storage sized by the original bodies, such as
    /// the proofs' exact reservation. It charges lowering's account once open.
    /// A crate without a ledger has no input-graph bound and pays nothing here;
    /// demanded instances pay the demand budget instead.
    /// # Errors
    /// Reports work or retention beyond the paying account's bound.
    pub(crate) fn pay_lowering_growth(
        &self,
        work: usize,
        bytes: usize,
    ) -> Result<(), &'static str> {
        super::lowering_account::pay_growth(self, work, bytes)
    }

    /// Run one demand traversal action inside a demand scope: every header
    /// query and payment it makes is collected instead of charging lowering's
    /// account, and returned as work and bytes for the demand budget to pay.
    /// The scope closes before this returns. Without an open account, or
    /// inside an enclosing scope, nothing is collected here.
    pub(crate) fn pay_demand_traversal<T>(
        &mut self,
        work: impl FnOnce(&mut Self) -> T,
    ) -> (T, [usize; 2]) {
        super::lowering_account::traverse(self, work)
    }

    /// Carry the demand traversal's boundary into emission: proof indices
    /// from `first` on were demanded, and `bytes` is what the traversal left
    /// on the demand budget.
    pub(crate) fn carry_demand(&self, first: usize, bytes: usize) {
        super::lowering_account::carry(self, first, bytes);
    }

    /// The carried first demanded index and demand bytes, if any.
    pub(crate) fn carried_demand(&self) -> Option<[usize; 2]> {
        super::lowering_account::carried(self)
    }

    /// Emit proof `index` inside a demand scope when it was demanded, and
    /// return what it charged there for the demand budget to pay. Originals
    /// still charge lowering's account. The scope closes before this returns.
    pub(crate) fn pay_demand_emission<T>(
        &self,
        index: usize,
        work: impl FnOnce() -> T,
    ) -> (T, [usize; 2]) {
        super::lowering_account::emit(self, index, work)
    }

    /// End emission's use of the carried demand boundary.
    pub(crate) fn settle_demand(&self) {
        super::lowering_account::settle(self);
    }

    /// Disjoint typed traversal/accounting borrows, never header or body permission.
    pub(crate) fn caller_input_store(
        &mut self,
    ) -> Result<(&mut crate::types::Store, super::Payments<'_>), &'static str> {
        let payments = caller_payments(
            self.must_use_contracts.as_deref(),
            self.source_bindings.as_deref(),
        )
        .map_err(|_| "caller inputs lack their actual source work/storage payer")?;
        Ok((&mut self.types, payments))
    }

    /// Header data only; callers still prove the exact call/body/instance.
    pub(crate) fn recorded_caller_tracking(&self, definition: DefId) -> Result<bool, &'static str> {
        if self.constructor_tracking_absent(definition)?
            || self.authored_async_block_constructor(definition)?
        {
            return Ok(false);
        }
        let origin = self
            .declaration_header(definition)?
            .map(|header| header.declaration);
        if matches!(
            origin,
            Some(crate::resolve::body_origin::DeclarationOrigin::Imported(_))
        ) {
            return super::super::imported::caller_tracking(self, definition);
        }
        if self.source_bindings.is_none() {
            return Ok(false);
        }
        if matches!(
            origin,
            Some(crate::resolve::body_origin::DeclarationOrigin::Source(_))
        ) && self
            .source_bindings
            .as_deref()
            .is_some_and(crate::sema::compiler_items::Catalog::uses_imported_roles)
        {
            return Ok(super::super::imported::inherited_tracking(self, definition).is_some());
        }
        let Some(headers) = self
            .must_use_contracts
            .as_deref()
            .and_then(|owner| owner.headers.as_deref())
            .map(|ledger| &ledger.local)
        else {
            if self.source_bindings.is_none() {
                return Ok(false);
            }
            return Err("caller tracking lacks completed source header data");
        };
        charge_query(headers, 1).map_err(|_| "caller header work budget exceeded")?;
        if let Some(key) = headers.definitions.get(&definition) {
            if !headers.complete {
                return Err("caller tracking source header is incomplete");
            }
            let header = headers
                .declarations
                .get(key)
                .ok_or("caller header identity disappeared")?;
            return Ok(header.tracking.tracked());
        }
        if self.function_indices.contains_key(&definition) {
            if self.authored_lending_constructor(definition) {
                return Ok(false);
            }
            return Err("source function lacks its caller policy header");
        }
        Err("imported caller tracking policy is unknown")
    }
    pub(crate) fn checked_caller_tracking(
        &self,
        report: &Report,
        definition: DefId,
    ) -> Result<bool, Error> {
        Ok(self.checked_tracking(report, definition, None)?.tracked())
    }
    pub(in crate::sema) fn checked_caller_tracking_with_owner_reads(
        &self,
        reads: &mut OwnerReads<'_>,
        definition: DefId,
    ) -> Result<bool, Error> {
        Ok(self
            .checked_tracking(reads.report(), definition, Some(reads))?
            .tracked())
    }
    /// Whether an implementation in this crate tracks its caller although the
    /// trait member `declaration` does not. A call that leaves the member's
    /// implementation to each instance of its body may then reach one.
    pub(in crate::sema) fn checked_tracked_override(
        &self,
        reads: &mut OwnerReads<'_>,
        declaration: DefId,
    ) -> Result<bool, Error> {
        Ok(
            self.checked_tracking(reads.report(), declaration, Some(reads))?
                == Tracking::Overridden,
        )
    }
    fn checked_tracking(
        &self,
        report: &Report,
        definition: DefId,
        reads: Option<&mut OwnerReads<'_>>,
    ) -> Result<Tracking, Error> {
        let actual = report
            .resolution
            .definitions
            .get(definition.0 as usize)
            .ok_or_else(|| Error::unlocated("caller policy has an invalid definition"))?;
        if actual.kind != DefKind::Function {
            if actual.kind == DefKind::AsyncBlock
                && (self.authored_lending_constructor(definition)
                    || self
                        .authored_async_block_constructor(definition)
                        .map_err(Error::unlocated)?)
            {
                return Ok(Tracking::Untracked);
            }
            if matches!(actual.kind, DefKind::Constructor | DefKind::Variant)
                && actual.namespace == crate::resolve::model::Namespace::Value
                && self
                    .constructor_tracking_absent(definition)
                    .map_err(Error::unlocated)?
            {
                return Ok(Tracking::Untracked);
            }
            return Err(Error::unlocated("caller policy requires a function"));
        }
        let Some(key) = actual.node else {
            if super::super::bootstrap_owner(report, definition)?
                || !super::super::imported::caller_tracking(self, definition)
                    .map_err(Error::unlocated)?
            {
                return Ok(Tracking::Untracked);
            }
            return Ok(Tracking::Explicit);
        };
        if report.package.source_core().is_none() {
            return Ok(super::super::imported::inherited_tracking(self, definition)
                .map_or(Tracking::Untracked, Tracking::Inherited));
        }
        let headers = self
            .must_use_contracts
            .as_deref()
            .and_then(|owner| owner.headers.as_deref())
            .map(|ledger| &ledger.local)
            .filter(|headers| headers.complete)
            .ok_or_else(|| Error::unlocated("caller source headers are incomplete"))?;
        charge_query(headers, 1)?;
        let header = headers
            .definitions
            .get(&definition)
            .filter(|node| **node == key)
            .and_then(|_| headers.declarations.get(&key))
            .ok_or_else(|| Error::unlocated("caller policy changed declaration identity"))?;
        validate_header_with(report, self, definition, key, header, reads)?;
        Ok(header.tracking)
    }

    /// A canonical nominal constructor is callable without a function header.
    fn constructor_tracking_absent(&self, definition: DefId) -> Result<bool, &'static str> {
        let Some(variant) = self.members.constructor(definition) else {
            return Ok(false);
        };
        let variant = self
            .members
            .variants
            .get(variant.0 as usize)
            .ok_or("caller constructor has no actual variant")?;
        let Some(crate::types::Kind::FunctionItem {
            item, signature, ..
        }) = self
            .definitions
            .get(definition.0 as usize)
            .copied()
            .flatten()
            .and_then(|ty| self.types.kind(ty))
        else {
            return Err("caller constructor has no canonical callable");
        };
        if item.0 != definition.0
            || self.function_indices.contains_key(&definition)
            || !matches!(self.types.kind(signature), Some(crate::types::Kind::Function { result, .. })
                if matches!(self.types.kind(result), Some(crate::types::Kind::Adt(owner, ..)) if owner == variant.owner))
        {
            return Err("caller constructor changed its actual callable or nominal owner");
        }
        Ok(true)
    }
}

/// Called only after the ordinary canonical override conformance succeeds.
pub(in crate::sema) fn inherit_tracking(
    report: &Report,
    facts: &mut Declarations,
    expected: DefId,
    actual: DefId,
) -> Result<(), Error> {
    let source = |definition: DefId| {
        report
            .resolution
            .definitions
            .get(definition.0 as usize)
            .filter(|definition| definition.kind == DefKind::Function)
            .and_then(|definition| definition.node)
    };
    if !facts.checked_caller_tracking(report, expected)? {
        // The member stays untracked. Its own header remembers that this
        // implementation is not, for the calls that select it per instance.
        if facts.checked_caller_tracking(report, actual)?
            && let Some(member) = source(expected)
            && let Some(header) = ledger(facts, 0)?.local.declarations.get_mut(&member)
            && header.tracking == Tracking::Untracked
        {
            header.tracking = Tracking::Overridden;
        }
        return Ok(());
    }
    if report.package.source_core().is_none() {
        return super::super::imported::record_inherited_tracking(facts, actual, expected);
    }
    let declaration = source(actual).ok_or_else(|| {
        Error::unlocated("inherited caller policy needs its actual source method")
    })?;
    let header: &mut Header = ledger(facts, 0)?
        .local
        .declarations
        .get_mut(&declaration)
        .ok_or_else(|| Error::unlocated("inherited caller policy lacks its actual header"))?;
    if header.tracking == Tracking::Untracked {
        header.tracking = Tracking::Inherited(expected);
    }
    Ok(())
}

pub(super) fn validate_intrinsic_annotations(
    report: &Report,
    facts: &Declarations,
    definition: DefId,
    declaration: NodeKey,
) -> Result<(), Error> {
    let Some(header) = facts
        .must_use_contracts
        .as_deref()
        .and_then(|owner| owner.headers.as_deref())
        .and_then(|ledger| ledger.local.declarations.get(&declaration))
    else {
        return Ok(());
    };
    let unit = report.package.unit(declaration.file);
    let mut panic_words = (false, false);
    let mut no_implicit_autorefs = false;
    let mut query_instability = false;
    for owner in &header.owners {
        super::charge_source_contract_query(facts, owner.effects.len())?;
        for (attribute, forest) in unit.retained_attributes(owner.effects.clone()) {
            match attribute.name(forest, unit.source.text()) {
                Some("rustc_lint_query_instability") => {
                    if query_instability
                        || report.resolution.foreign_owners.contains_key(&definition)
                    {
                        return Err(Error::at(
                            declaration.file,
                            attribute.span.start,
                            "duplicate or foreign rustc_lint_query_instability marker",
                        ));
                    }
                    query_instability = true;
                }
                Some("rustc_no_implicit_autorefs") => {
                    if no_implicit_autorefs
                        || report.resolution.foreign_owners.contains_key(&definition)
                    {
                        return Err(Error::at(
                            declaration.file,
                            attribute.span.start,
                            "duplicate or foreign raw autoref marker",
                        ));
                    }
                    no_implicit_autorefs = true;
                }

                Some("rustc_inherit_overflow_checks")
                    if report.resolution.foreign_owners.contains_key(&definition)
                        || facts
                            .associated
                            .owner(definition)
                            .and_then(|owner| facts.associated.get(owner))
                            .is_some_and(|owner| {
                                matches!(
                                    owner.kind,
                                    crate::sema::associated::OwnerKind::Trait { .. }
                                )
                            }) =>
                {
                    return Err(Error::at(
                        declaration.file,
                        attribute.span.start,
                        "inherited overflow policy requires a free or implementation function",
                    ));
                }
                Some("rustc_do_not_const_check") => panic_words.0 = true,
                Some("rustc_const_stable_indirect") => panic_words.1 = true,
                Some("rustc_intrinsic_const_stable_indirect")
                    if report.resolution.scopes
                        [report.resolution.definitions[definition.0 as usize].scope.0 as usize]
                        .associated =>
                {
                    return Err(Error::at(
                        declaration.file,
                        attribute.span.start,
                        "intrinsic const policy requires a free function",
                    ));
                }
                _ => {}
            }
        }
    }
    super::internal_constness::validate_words(report, facts, definition, declaration, panic_words)
}
impl Declarations {
    pub(crate) fn intrinsic_const_stable_indirect(
        &self,
        report: &Report,
        definition: DefId,
    ) -> Result<bool, Error> {
        let _ = self.checked_caller_tracking(report, definition)?;
        let actual = report
            .resolution
            .definitions
            .get(definition.0 as usize)
            .and_then(|definition| definition.node)
            .ok_or_else(|| {
                Error::unlocated("intrinsic const policy has no actual source declaration")
            })?;
        let header = self
            .must_use_contracts
            .as_deref()
            .and_then(|owner| owner.headers.as_deref())
            .and_then(|ledger| ledger.local.declarations.get(&actual))
            .ok_or_else(|| Error::unlocated("intrinsic const policy lost its completed header"))?;
        let unit = report.package.unit(actual.file);
        for owner in &header.owners {
            super::charge_source_contract_query(self, owner.effects.len())?;
            for (attribute, forest) in unit.retained_attributes(owner.effects.clone()) {
                if attribute.name(forest, unit.source.text())
                    == Some("rustc_intrinsic_const_stable_indirect")
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
#[path = "../../../tests/invariants/tracked_calls.rs"]
mod tests;
