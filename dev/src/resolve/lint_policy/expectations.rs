//! Cold, owner-authenticated expectation identities and declaration annotations.
#[cfg(test)]
#[path = "../../../tests/invariants/lint_scope_completion.rs"]
mod completion_tests;
use super::{
    Lint, Violation,
    producer::{Producer, Tail, deprecation_declaration, invalid},
};
use crate::support::hash::HashMap;
use crate::{
    resolve::{package::Package, unit::NodeKey},
    syntax::token_tree::Span,
};
use std::{cell::Cell, num::NonZeroU32, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ExpectationId(NonZeroU32);

impl ExpectationId {
    pub(super) fn from_index(index: usize) -> Option<Self> {
        NonZeroU32::new(u32::try_from(index.checked_add(1)?).ok()?).map(Self)
    }

    pub(super) const fn index(self) -> usize {
        self.0.get() as usize - 1
    }
}

#[derive(Clone, Copy)]
pub(super) struct ExpectationLocation {
    pub owner: Tail,
    pub first: ExpectationId,
}
pub(super) struct Expectation {
    pub effect: u32,
    pub ordinal: u32,
    pub span: Span,
    pub lint: Lint,
    pub members: u64,
    pub reason: Option<Box<str>>,
    pub early: Cell<bool>,
}
pub(super) struct Deprecation {
    pub span: Span,
    pub note: Option<Box<str>>,
    pub since: Option<Box<str>>,
    pub suggestion: Option<(Box<str>, Span)>,
    pub release: super::deprecated_since::Since,
}
#[derive(Clone, Copy)]
pub(crate) struct DeprecationNotice<'a> {
    pub(crate) note: &'a str,
    pub(crate) future: bool,
}
impl DeprecationNotice<'_> {
    pub(crate) fn warning(self) -> crate::support::diagnostics::WarningCode {
        use crate::support::diagnostics::WarningCode;
        if self.future {
            WarningCode::DeprecatedInFuture
        } else {
            WarningCode::Deprecated
        }
    }
    pub(crate) fn subject(self, subject: &str) -> String {
        if self.future {
            format!("use of {subject} scheduled for deprecation: {}", self.note)
        } else {
            format!("use of deprecated {subject}: {}", self.note)
        }
    }
}
pub(crate) struct SourceDeprecation<'a> {
    pub key: NodeKey,
    pub declaration: NodeKey,
    pub tail: Tail,
    release: super::deprecated_since::Since,
    pub staged: bool,
    pub since: Option<&'a str>,
    pub note: Option<&'a str>,
    pub suggestion: Option<&'a str>,
}
impl SourceDeprecation<'_> {
    pub(crate) fn transport_since(
        &self,
    ) -> Result<crate::support::crates::generics::source::DeprecationSince, &'static str> {
        use super::deprecated_since::Since;
        use crate::resolve::stability;
        use crate::support::crates::generics::source::{AvailabilitySince, DeprecationSince};
        Ok(match self.release {
            Since::Unspecified => DeprecationSince::Unspecified,
            Since::Future => DeprecationSince::Future,
            Since::NonStandard => DeprecationSince::Nonstandard(Box::from(
                self.since
                    .ok_or("nonstandard deprecation release lost its text")?,
            )),
            Since::Version(version) => DeprecationSince::Version(match version {
                stability::Since::Current => AvailabilitySince::Current,
                stability::Since::Version {
                    major,
                    minor,
                    patch,
                } => AvailabilitySince::Version {
                    major,
                    minor,
                    patch,
                },
            }),
        })
    }
}
pub(crate) struct PendingExpectation<'a> {
    pub id: ExpectationId,
    pub owner: NodeKey,
    pub span: Span,
    pub reason: Option<&'a str>,
    pub self_expect: bool,
    pub resolution_complete: bool,
    pub ordinal: u32,
}
pub(super) struct Domain {
    cap: crate::support::diagnostics::LintCap,
    deferred: u32,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Fulfilled,
    Finalized,
}
pub(crate) struct Progress {
    domain: Arc<Domain>,
    states: HashMap<ExpectationId, State>,
}
impl Producer {
    pub(super) fn cap(&self) -> crate::support::diagnostics::LintCap {
        self.domain
            .as_ref()
            .map_or(crate::support::diagnostics::LintCap::Uncapped, |domain| {
                domain.cap
            })
    }
    pub(super) fn ensure_domain(&mut self, key: NodeKey) -> Result<(), Violation> {
        self.ensure_cap_domain(key, self.cap())
    }
    pub(super) fn ensure_cap_domain(
        &mut self,
        key: NodeKey,
        cap: crate::support::diagnostics::LintCap,
    ) -> Result<(), Violation> {
        if let Some(domain) = &self.domain {
            if domain.cap != cap {
                return Err(invalid(key, "lint domain changed its immutable cap"));
            }
        } else {
            if self.sealed {
                return Err(invalid(
                    key,
                    "sealed lint producer cannot change its cap domain",
                ));
            }
            self.reserve_diagnostic(key, 2 * size_of::<usize>() + size_of::<Domain>())?;
            self.domain = Some(Arc::new(Domain { cap, deferred: 0 }));
        }
        Ok(())
    }
    pub(super) fn publish_deferred(&mut self, key: NodeKey, count: u32) -> Result<(), Violation> {
        if count == 0 {
            return Ok(());
        }
        self.reserve_diagnostic(key, 0)?;
        if !self.cap().suppresses_lints() || self.sealed {
            return Err(invalid(
                key,
                "deferred diagnostic requires its active capped producer",
            ));
        }
        self.ensure_domain(key)?;
        let domain = self.domain.as_mut().and_then(Arc::get_mut).ok_or_else(|| {
            invalid(
                key,
                "deferred diagnostics cannot mutate a borrowed request domain",
            )
        })?;
        domain.deferred = domain
            .deferred
            .checked_add(count)
            .ok_or_else(|| invalid(key, "deferred diagnostic count exceeds 32 bits"))?;
        Ok(())
    }
    pub(crate) fn deferred_expectation_count(
        &self,
        package: &Package,
        key: NodeKey,
    ) -> Result<u32, Violation> {
        self.require_cap(package, key)?;
        Ok(self.domain.as_ref().map_or(0, |domain| domain.deferred))
    }
    pub(crate) fn new_progress(&self, key: NodeKey) -> Result<Option<Box<Progress>>, Violation> {
        self.attribute_read(key, 1)?;
        if self.expectation_locations.is_empty() {
            return Ok(None);
        }
        let Some(domain) = &self.domain else {
            return Ok(None);
        };
        self.diagnostic_read(key, size_of::<Progress>())?;
        Ok(Some(Box::new(Progress {
            domain: Arc::clone(domain),
            states: HashMap::default(),
        })))
    }
    pub(crate) fn validate_progress(
        &self,
        progress: &Progress,
        key: NodeKey,
    ) -> Result<(), Violation> {
        self.attribute_read(key, 1)?;
        if self
            .domain
            .as_ref()
            .is_none_or(|domain| !Arc::ptr_eq(domain, &progress.domain) || domain.cap != self.cap())
        {
            return Err(invalid(
                key,
                "lint request progress belongs to another producer",
            ));
        }
        Ok(())
    }
    fn expectation_row(
        &self,
        package: &Package,
        id: ExpectationId,
        key: NodeKey,
    ) -> Result<&Expectation, Violation> {
        self.require_cap(package, key)?;
        self.attribute_read(key, 1)?;
        let location = self
            .expectation_locations
            .get(id.index())
            .ok_or_else(|| invalid(key, "unknown lint expectation identity"))?;
        let owner = self.record(location.owner, key)?;
        self.authenticate(package, owner)?;
        let row = owner
            .parsed
            .expectations
            .get(id.index() - location.first.index())
            .ok_or_else(|| invalid(key, "unknown lint expectation identity"))?;
        self.attribute_read(
            key,
            1 + owner.parsed.witnesses.len().checked_ilog2().unwrap_or(0) as usize,
        )?;
        let witness = owner
            .parsed
            .witnesses
            .binary_search_by_key(&row.effect, |witness| witness.effect)
            .ok()
            .and_then(|index| owner.parsed.witnesses.get(index));
        if witness.is_none_or(|witness| witness.attribute.span != row.span) {
            return Err(invalid(key, "lint expectation source identity changed"));
        }
        Ok(row)
    }
    fn event_row(
        &self,
        package: &Package,
        id: ExpectationId,
        key: NodeKey,
        lint: Lint,
    ) -> Result<&Expectation, Violation> {
        let row = self.expectation_row(package, id, key)?;
        if lint.mask().is_none_or(|mask| row.members & mask == 0) {
            return Err(invalid(
                key,
                "lint event belongs to another expectation consumer",
            ));
        }
        if row.lint == Lint::UnfulfilledExpectations {
            return Err(invalid(
                key,
                "unfulfilled lint expectations cannot fulfill themselves",
            ));
        }
        Ok(row)
    }
    pub(crate) fn fulfill_early(
        &self,
        package: &Package,
        id: ExpectationId,
        key: NodeKey,
        lint: Lint,
    ) -> Result<(), Violation> {
        self.event_row(package, id, key, lint)?.early.set(true);
        Ok(())
    }
    pub(crate) fn fulfill(
        &self,
        package: &Package,
        id: ExpectationId,
        key: NodeKey,
        lint: Lint,
        progress: &mut Progress,
    ) -> Result<(), Violation> {
        self.validate_progress(progress, key)?;
        self.event_row(package, id, key, lint)?;
        self.record_progress(progress, id, key, State::Fulfilled)
    }
    fn record_progress(
        &self,
        progress: &mut Progress,
        id: ExpectationId,
        key: NodeKey,
        state: State,
    ) -> Result<(), Violation> {
        self.attribute_read(key, 1)?;
        if let Some(&previous) = progress.states.get(&id) {
            return if previous == state {
                Ok(())
            } else {
                Err(invalid(
                    key,
                    "completed lint expectation cannot change its outcome",
                ))
            };
        }
        let growth = crate::support::retained::Growth::map::<ExpectationId, State>(
            progress.states.len(),
            progress.states.capacity(),
            1,
        );
        self.diagnostic_payload(key, 1 + growth.work, growth.bytes)?;
        progress.states.insert(id, state);
        Ok(())
    }
    pub(crate) fn pending<'a>(
        &'a self,
        package: &Package,
        progress: &Progress,
    ) -> Result<Vec<PendingExpectation<'a>>, Violation> {
        let root = NodeKey {
            file: package.modules[0].file,
            node: package.modules[0].root,
        };
        self.validate_progress(progress, root)?;
        let mut result = Vec::new();
        for locations in self
            .expectation_locations
            .chunk_by(|a, b| a.owner == b.owner)
        {
            self.attribute_read(root, 1)?;
            let location = locations[0];
            let owner = self.record(location.owner, root)?;
            self.authenticate(package, owner)?;
            for (index, row) in owner.parsed.expectations.iter().enumerate() {
                self.attribute_read(owner.key, 1)?;
                let id = ExpectationId::from_index(location.first.index() + index)
                    .ok_or_else(|| invalid(owner.key, "expectation index overflow"))?;
                if row.early.get() || progress.states.contains_key(&id) {
                    continue;
                }
                let growth = crate::support::retained::Growth::vector::<PendingExpectation<'_>>(
                    result.len(),
                    result.capacity(),
                    1,
                );
                self.diagnostic_payload(owner.key, 1 + growth.work, growth.bytes)?;
                result.push(PendingExpectation {
                    id,
                    owner: owner.key,
                    span: row.span,
                    reason: row.reason.as_deref(),
                    self_expect: row.lint == Lint::UnfulfilledExpectations,
                    resolution_complete: matches!(
                        row.lint,
                        Lint::HiddenGlobReexports | Lint::IneffectiveUnstableTraitImpl
                    ),
                    ordinal: row.ordinal,
                });
            }
        }
        Ok(result)
    }
    pub(crate) fn finalized(
        &self,
        package: &Package,
        id: ExpectationId,
        key: NodeKey,
        progress: &mut Progress,
    ) -> Result<(), Violation> {
        self.validate_progress(progress, key)?;
        self.expectation_row(package, id, key)?;
        self.record_progress(progress, id, key, State::Finalized)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum EarlyDeprecation {
    Local(NodeKey, Tail),
    Imported(usize),
}

impl EarlyDeprecation {
    pub(crate) fn notice<'a>(
        self,
        key: NodeKey,
        producer: &'a Producer,
        package: &Package,
        imported: impl Fn(usize) -> Option<DeprecationNotice<'a>>,
    ) -> Result<DeprecationNotice<'a>, Violation> {
        match self {
            Self::Local(target, origin) => producer.deprecation_notice(package, origin, target),
            Self::Imported(index) => imported(index)
                .ok_or_else(|| invalid(key, "imported macro deprecation lost its definition")),
        }
    }
}

pub(super) struct Early {
    pub key: NodeKey,
    pub target: EarlyDeprecation,
    pub offset: u32,
    pub introduction: crate::expand::marks::ExpansionId,
}
impl Producer {
    pub(crate) fn early_warning(
        &mut self,
        key: NodeKey,
        target: EarlyDeprecation,
        offset: u32,
        introduction: crate::expand::marks::ExpansionId,
    ) -> Result<(), Violation> {
        let growth = crate::support::retained::Growth::vector::<Early>(
            self.early.len(),
            self.early.capacity(),
            1,
        );
        self.reserve_diagnostic(key, growth.bytes)?;
        self.attribute_read(key, 1 + growth.work)?;
        self.early.push(Early {
            key,
            target,
            offset,
            introduction,
        });
        Ok(())
    }
    pub(crate) fn early_warnings<'a>(
        &'a self,
        package: &Package,
        imported: impl Fn(usize) -> Option<DeprecationNotice<'a>>,
        project: impl Fn(crate::resolve::package::Error) -> crate::resolve::package::Error,
    ) -> Result<Vec<(NodeKey, crate::resolve::package::Warning)>, Violation> {
        let mut result = Vec::new();
        for event in &self.early {
            let notice = event.target.notice(event.key, self, package, &imported)?;
            self.diagnostic_read(
                event.key,
                notice
                    .note
                    .len()
                    .saturating_add(if notice.future { 50 } else { 40 }),
            )?;
            let mut raw = crate::resolve::package::Error::at(
                event.key.file,
                event.offset,
                notice.subject("macro"),
            );
            raw.introduction = event.introduction;
            let diagnostic = project(raw);
            let (steps, bytes) = diagnostic
                .warning_payload()
                .ok_or_else(|| invalid(event.key, "early warning has a nested carrier"))?;
            self.diagnostic_payload(
                event.key,
                steps,
                bytes.saturating_add(4 * size_of::<(NodeKey, crate::resolve::package::Warning)>()),
            )?;
            result.push((
                event.key,
                crate::resolve::package::Warning {
                    code: notice.warning(),
                    diagnostic,
                },
            ));
        }
        Ok(result)
    }
}
#[cfg(test)]
#[path = "../../../tests/invariants/lint_expectations.rs"]
mod tests;

impl Producer {
    pub(crate) fn deprecation_owner(
        &self,
        package: &Package,
        key: NodeKey,
    ) -> Result<Option<Tail>, Violation> {
        self.attribute_read(key, 1)?;
        let Some(&tail) = self.index.get(&key) else {
            return Ok(None);
        };
        let owner = self.record(tail, key)?;
        self.authenticate(package, owner)?;
        Ok(owner.parsed.deprecated.as_ref().map(|_| tail))
    }
    pub(crate) fn deprecation_in<'a>(
        &'a self,
        package: &Package,
        key: NodeKey,
        module: crate::resolve::package::ModuleId,
    ) -> Result<Option<(Tail, DeprecationNotice<'a>)>, Violation> {
        self.deprecation_tail_in(package, key, module)?
            .map(|tail| {
                self.deprecation_notice(package, tail, key)
                    .map(|notice| (tail, notice))
            })
            .transpose()
    }

    fn deprecation_tail_in(
        &self,
        package: &Package,
        key: NodeKey,
        mut module: crate::resolve::package::ModuleId,
    ) -> Result<Option<Tail>, Violation> {
        if let Some(tail) = self.deprecation_owner(package, key)? {
            return Ok(Some(tail));
        }
        for _ in 0..package.modules.len() {
            self.attribute_read(key, 1)?;
            let entry = package
                .modules
                .get(module.0 as usize)
                .ok_or_else(|| invalid(key, "deprecation module is foreign"))?;
            for source in [
                Some(NodeKey {
                    file: entry.file,
                    node: entry.root,
                }),
                entry.declaration,
            ]
            .into_iter()
            .flatten()
            {
                if let Some(tail) = self.deprecation_owner(package, source)? {
                    return Ok(Some(tail));
                }
            }
            let Some(parent) = entry.parent else {
                return Ok(None);
            };
            module = parent;
        }
        Err(invalid(
            key,
            "deprecation module ancestry exceeds actual inventory",
        ))
    }
    pub(crate) fn deprecation_notice<'a>(
        &'a self,
        package: &Package,
        tail: Tail,
        key: NodeKey,
    ) -> Result<DeprecationNotice<'a>, Violation> {
        let owner = self.record(tail, key)?;
        self.authenticate(package, owner)?;
        let row = owner
            .parsed
            .deprecated
            .as_ref()
            .ok_or_else(|| invalid(key, "deprecation origin lost its annotation"))?;
        row.validate_staged(package, owner.key)?;
        let future = !row.active(package, owner.key);
        let note = row.note.as_deref().unwrap_or(if future {
            "no deprecation reason supplied"
        } else {
            "use of deprecated declaration"
        });
        Ok(DeprecationNotice { note, future })
    }
}

impl Producer {
    fn source_deprecation<'a>(
        &self,
        package: &Package,
        owner: &'a super::producer::Owner,
        tail: Tail,
    ) -> Result<SourceDeprecation<'a>, Violation> {
        self.authenticate(package, owner)?;
        let row = owner
            .parsed
            .deprecated
            .as_ref()
            .ok_or_else(|| invalid(owner.key, "source deprecation annotation is missing"))?;
        row.validate_staged(package, owner.key)?;
        Ok(SourceDeprecation {
            key: owner.key,
            declaration: deprecation_declaration(package, owner.key, |source| {
                self.attribute_read(source, 1)
            })?,
            tail,
            staged: package.staged_crate(owner.key.file),
            release: row.release,
            since: row.since.as_deref(),
            note: row.note.as_deref(),
            suggestion: row.suggestion.as_ref().map(|(text, _)| text.as_ref()),
        })
    }

    pub(crate) fn source_deprecation_in(
        &self,
        package: &Package,
        key: NodeKey,
        module: crate::resolve::package::ModuleId,
    ) -> Result<Option<SourceDeprecation<'_>>, Violation> {
        self.deprecation_tail_in(package, key, module)?
            .map(|tail| self.source_deprecation(package, self.record(tail, key)?, tail))
            .transpose()
    }

    pub(crate) fn source_deprecations<'a>(
        &'a self,
        package: &'a Package,
    ) -> impl Iterator<Item = Result<SourceDeprecation<'a>, Violation>> + 'a {
        self.owners.iter().filter_map(move |owner| {
            if let Err(error) = self.attribute_read(owner.key, 1) {
                return Some(Err(error));
            }
            owner.parsed.deprecated.as_ref()?;
            Some((|| {
                let tail =
                    self.index.get(&owner.key).copied().ok_or_else(|| {
                        invalid(owner.key, "source deprecation owner lost its index")
                    })?;
                self.source_deprecation(package, owner, tail)
            })())
        })
    }

    pub(crate) fn has_expectations(&self) -> bool {
        !self.expectation_locations.is_empty()
    }
    pub(crate) fn require_deprecation_transport(&self, package: &Package) -> Result<(), Violation> {
        for owner in &self.owners {
            self.attribute_read(owner.key, 1)?;
            if let Some(row) = &owner.parsed.deprecated {
                self.authenticate(package, owner)?;
                return Err(Violation {
                    key: owner.key,
                    offset: row.span.start,
                    message: "deprecation declaration transport is not implemented for this metadata profile",
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
const _: [(); 48] = [(); size_of::<Expectation>()];
