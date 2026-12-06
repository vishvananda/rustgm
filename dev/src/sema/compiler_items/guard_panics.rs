//! Ordinary panic declarations are distinct from compiler-generated guard calls.
use super::{
    Catalog,
    arithmetic_guards::{self, Route},
};
use crate::{
    resolve::{
        bindings::Declaration,
        body_origin::{DeclarationOrigin, ProofSite},
        expansion::Report,
        package::Error,
    },
    sema::{model::Declarations, values::LocationId},
    support::bindings::LangItem,
    types::instance::Instance,
};

#[derive(Clone, Copy, Default)]
pub(crate) struct FutureGuards {
    pub completed: Option<FutureGuard>,
    pub poisoned: Option<FutureGuard>,
}

#[derive(Clone, Copy)]
pub(crate) struct FutureGuard {
    pub instance: Instance,
    pub caller: Option<LocationId>,
}

impl FutureGuards {
    pub(crate) fn prepare(
        report: &Report,
        facts: &mut Declarations,
        site: ProofSite,
    ) -> Result<Self, String> {
        Self::prepare_for(
            report,
            facts,
            site,
            (
                LangItem::PanicAsyncFnResumed,
                LangItem::PanicAsyncFnResumedPanic,
            ),
        )
    }

    pub(crate) fn prepare_coroutine(
        report: &Report,
        facts: &mut Declarations,
        site: ProofSite,
    ) -> Result<Self, String> {
        Self::prepare_for(
            report,
            facts,
            site,
            (
                LangItem::PanicCoroutineResumed,
                LangItem::PanicCoroutineResumedPanic,
            ),
        )
    }

    fn prepare_for(
        report: &Report,
        facts: &mut Declarations,
        site: ProofSite,
        (completed, poisoned): (LangItem, LangItem),
    ) -> Result<Self, String> {
        let mut hook = |role| {
            future_route(report, facts, role)?
                .map(|route| future_guard(report, facts, site, route))
                .transpose()
        };
        Ok(Self {
            completed: hook(completed)?,
            poisoned: hook(poisoned)?,
        })
    }

    pub(crate) const fn installed(self) -> bool {
        self.completed.is_some() || self.poisoned.is_some()
    }

    pub(crate) fn added_values(self) -> usize {
        usize::from(self.installed())
            + 2 * (usize::from(self.completed.is_some()) + usize::from(self.poisoned.is_some()))
    }
}

fn future_route(
    report: &Report,
    facts: &mut Declarations,
    role: LangItem,
) -> Result<Option<Route>, String> {
    if let Some(route) = arithmetic_guards::prepare(report, facts, role)? {
        return Ok(Some(route));
    }
    if installed(facts, role)? {
        return Err(
            "source future panic hook requires its actual safe, nullary, diverging function".into(),
        );
    }
    Ok(None)
}

fn future_guard(
    report: &Report,
    facts: &mut Declarations,
    site: ProofSite,
    route: Route,
) -> Result<FutureGuard, String> {
    let caller = if route.tracked {
        arithmetic_guards::prepare_location(report, facts, site)?;
        Some(
            facts
                .source_bindings
                .as_deref()
                .and_then(|catalog| catalog.guard_location(site))
                .ok_or("tracked future guard lost its authored caller site")?,
        )
    } else {
        None
    };
    Ok(FutureGuard {
        instance: route.instance,
        caller,
    })
}

pub(super) fn complete(
    report: &Report,
    facts: &Declarations,
    catalog: &Catalog,
) -> Result<[Option<LangItem>; LangItem::GUARD_PANICS.len()], Error> {
    let mut completed = [None; LangItem::GUARD_PANICS.len()];
    for (slot, role) in LangItem::GUARD_PANICS.into_iter().enumerate() {
        completed[slot] = super::headers::functions::complete(report, facts, catalog, role)?;
    }
    Ok(completed)
}

/// A reached compiler guard cannot silently substitute the course abort for an
/// installed source hook. Ordinary calls still use the checked authored body.
pub(in crate::sema) fn require_guard(
    facts: &Declarations,
    role: LangItem,
) -> Result<(), &'static str> {
    if installed(facts, role)? {
        // A waived guard keeps the course abort: the program traps where the
        // installed source hook would have reported the failed assertion.
        return crate::support::bringup::waiving(Err(
            "compiler assertion requires checked source panic signature, caller and runtime routing",
        ));
    }
    Ok(())
}

fn installed(facts: &Declarations, role: LangItem) -> Result<bool, &'static str> {
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return Ok(false);
    };
    if !LangItem::GUARD_PANICS.contains(&role) {
        return Err("compiler assertion requested a different language role");
    }
    let Some(actual) = catalog.validated_role(role)? else {
        return Ok(false);
    };
    let DeclarationOrigin::Source(origin) = actual.origin else {
        return Err("imported compiler assertion requires authenticated panic operation transport");
    };
    crate::sema::header_attributes::source_payments(facts.must_use_contracts.as_deref())
        .map_err(|_| "source compiler assertion lacks or exhausted its completed producer budget")?
        .charge(4, 0)?;
    super::headers::functions::current(
        facts,
        Declaration {
            definition: actual.definition,
            parent: actual.parent,
            origin,
        },
    )?;
    Ok(true)
}

#[cfg(test)]
#[path = "../../../tests/invariants/assertion_guards.rs"]
mod tests;
