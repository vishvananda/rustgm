//! Demand concrete CFGs from checked templates before ordinary executable lowering.
mod artifact_client;
pub use artifact_client::with_provided_client;
mod demand;
#[cfg(test)]
pub(super) use demand::record_demand;
pub(super) use demand::{BODIES_EXCEEDED, BODY_BYTES};
mod dependencies;
mod export_census;
pub use export_census::{DeclCensus, DeclFailure, ExportCensus, inspect_declaration_exports};
mod namespace_snapshot;
mod proof;
mod staged_originals;
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "private namespace transaction awaits qualified module-contract publication; public profile guards remain closed"
    )
)]
pub(crate) use namespace_snapshot::inspect_source_namespace;
#[cfg(test)]
#[path = "../../tests/invariants/module_snapshot_fixture.rs"]
mod namespace_fixtures;
#[cfg(test)]
pub(crate) use namespace_fixtures::namespace_fixture;
#[cfg(test)]
#[path = "../../tests/invariants/upstream_originals.rs"]
mod upstream_originals;
pub use super::transported_source::SourceInspection;
pub(crate) use super::transported_source::TraitInspection;
pub use crate::sema::crates::authored_export::SourceWork;
use crate::{
    body, borrow,
    resolve::{expansion::Report, model::DefId, package::Error},
    sema::model::Declarations,
    support::bindings::LangItem,
};
use std::ops::ControlFlow;

/// Inspect actual source-provider transport rows after complete original,
/// instance and assembly success. This publishes no metadata descriptor or
/// imported role/execution permission.
/// # Errors
/// Preserves unsupported source forms, incomplete coverage and every ordinary
/// proof/lowering failure before returning neutral observations.
pub fn inspect_source_transport(
    report: &Report,
    facts: &mut Declarations,
    identity: &crate::support::crates::CrateIdentity,
    prepared: crate::pipeline::Prepared,
) -> Result<SourceInspection, Error> {
    inspect_source_rows(report, facts, identity, prepared, false)
}

/// Inspect complete actual numbering rows as unpaid development data.
/// This entry cannot publish a descriptor or activate imported defaults.
/// # Errors
/// Preserves original proof failures and incomplete allocation/unit transport.
pub fn inspect_source_transport_with_numbering(
    report: &Report,
    facts: &mut Declarations,
    identity: &crate::support::crates::CrateIdentity,
    prepared: crate::pipeline::Prepared,
) -> Result<SourceInspection, Error> {
    inspect_source_rows(report, facts, identity, prepared, true)
}

fn inspect_source_rows(
    report: &Report,
    facts: &mut Declarations,
    identity: &crate::support::crates::CrateIdentity,
    prepared: crate::pipeline::Prepared,
    numbered: bool,
) -> Result<SourceInspection, Error> {
    collect_source(
        report,
        facts,
        prepared,
        |facts, checked| {
            if numbered {
                super::transported_source::Source::begin_numbered(report, facts, checked, identity)
            } else {
                super::transported_source::Source::begin(report, facts, checked, identity)
            }
            .map_err(|e| diagnostic(report, None, e.into()))
        },
        |source, _| {
            source
                .complete()
                .map_err(|e| diagnostic(report, None, e.into()))
        },
    )
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "private numbered trait inputs await semantic body domains and complete Provided original/instance proof; public guards stay closed"
    )
)]
pub(crate) fn inspect_source_trait_inputs_with_numbering(
    report: &Report,
    facts: &mut Declarations,
    identity: &crate::support::crates::CrateIdentity,
    prepared: crate::pipeline::Prepared,
) -> Result<TraitInspection, Error> {
    collect_source(
        report,
        facts,
        prepared,
        |facts, checked| {
            super::transported_source::Source::begin_trait_numbered(
                report, facts, checked, identity,
            )
        },
        |source, facts| source.complete_trait_numbered(report, facts),
    )
}

fn collect_source<R>(
    report: &Report,
    facts: &mut Declarations,
    prepared: crate::pipeline::Prepared,
    begin: impl FnOnce(
        &mut Declarations,
        &borrow::templates::Checked<'_>,
    ) -> Result<super::transported_source::Source, Error>,
    complete: impl FnOnce(super::transported_source::Source, &mut Declarations) -> Result<R, Error>,
) -> Result<R, Error> {
    inspect_staged(
        report,
        facts,
        prepared,
        |facts, checked| {
            let source = begin(facts, checked)?;
            let exports = super::roots::exports(facts, &[])
                .map_err(|e| diagnostic(report, None, e.into()))?;
            Ok(ControlFlow::Continue((None, exports, source)))
        },
        |source, facts, proved, input| {
            source
                .collect(facts, proved, input)
                .map_err(|e| diagnostic(report, None, e.into()))
        },
        |facts, assembled, roots, source| {
            super::build_assembled(facts, assembled, roots)
                .map_err(|e| diagnostic(report, e.node, e.message.into()))?;
            complete(source, facts)
        },
        Construction::Complete,
    )?
}

/// Compile selected instances using retained syntax/type facts and checked templates.
/// Each demanded body has its own substituted contract; source keys are diagnostic
/// identities, never keys that combine different instances' lifetime contexts.
/// # Errors
/// Rejects invalid unused templates, unsupported demanded bodies, proof failures
/// and bounded instance growth.
pub fn build(
    report: &Report,
    facts: &mut Declarations,
    entry: DefId,
) -> Result<crate::lowir::program::Program, Error> {
    build_prepared(report, facts, entry, crate::pipeline::Prepared::default())
}

/// Consume defining CFGs and contracts already built for semantic dependencies.
/// # Errors
/// Applies the same complete template and instance gates as `build`.
pub fn build_prepared(
    report: &Report,
    facts: &mut Declarations,
    entry: DefId,
    prepared: crate::pipeline::Prepared,
) -> Result<crate::lowir::program::Program, Error> {
    build_roots_prepared(report, facts, super::Roots::executable(entry), prepared)
}

pub(crate) fn build_selected_prepared(
    report: &Report,
    facts: &mut Declarations,
    entry: DefId,
    prepared: crate::pipeline::Prepared,
    preparation: &mut dyn crate::sema::dispatch::Preparation,
) -> Result<crate::lowir::program::Program, Error> {
    if report.package.staged_consumer().is_none() {
        return Err(diagnostic(
            report,
            None,
            "selected lowering requires its actual private consumer".into(),
        ));
    }
    inspect_staged(
        report,
        facts,
        prepared,
        |facts, _| {
            let exports = super::roots::exports(facts, &[])
                .map_err(|e| diagnostic(report, None, e.into()))?;
            Ok(ControlFlow::Continue((Some(entry), exports, ())))
        },
        staged_originals::ignore,
        |facts, assembled, roots, ()| super::build_assembled(facts, assembled, roots),
        Construction::Imported(preparation),
    )?
    .map_err(|error| diagnostic(report, error.node, error.message.into()))
}
/// Check and lower explicit library roots alongside canonical registry exports.
/// # Errors
/// Applies the same template, ownership and instance gates as executable lowering.
pub fn build_roots_prepared(
    report: &Report,
    facts: &mut Declarations,
    roots: super::Roots<'_>,
    prepared: crate::pipeline::Prepared,
) -> Result<crate::lowir::program::Program, Error> {
    let mut program = inspect_roots(report, facts, roots, prepared, |facts, assembled, roots| {
        super::build_assembled(facts, assembled, roots)
    })?
    .map_err(|e| diagnostic(report, e.node, e.message.into()))?;
    // An executable's final crate gets rustc's allocator shim.
    let requests = super::allocator_shim::Requests::read(&report.package)
        .map_err(|message| diagnostic(report, None, message.into()))?;
    super::allocator_shim::install(&mut program, requests)
        .map_err(|message| diagnostic(report, None, message))?;
    Ok(program)
}

/// Prove source originals before forming the library's transport interface and roots.
/// # Errors
/// Preserves source proof failures ahead of metadata profile restrictions; demanded
/// instances and lowering still complete before either artifact is returned.
pub fn build_library_prepared(
    report: &Report,
    facts: &mut Declarations,
    identity: crate::support::crates::CrateIdentity,
    prepared: crate::pipeline::Prepared,
) -> Result<
    (
        crate::lowir::program::Program,
        crate::support::crates::Interface,
    ),
    Error,
> {
    if report.package.source_core().is_some() {
        return build_source_library_profile(
            report,
            facts,
            identity,
            prepared,
            SourcePublication::LegacyFunctions,
        );
    }
    let mut interface = None;
    let program = inspect_selected(
        report,
        facts,
        prepared,
        |facts, checked| {
            let exported = crate::sema::crates::export_with_originals(
                report,
                facts,
                identity,
                |facts, requests, base| {
                    super::crate_originals::export(report, facts, checked, requests, base)
                },
            )?;
            let roots = super::roots::exports(facts, &exported.roots)
                .map_err(|e| diagnostic(report, None, e.into()))?;
            interface = Some(exported.interface);
            Ok((None, roots))
        },
        super::build_assembled,
    )?
    .map_err(|e| diagnostic(report, e.node, e.message.into()))?;
    let interface = interface
        .ok_or_else(|| diagnostic(report, None, "missing checked library exports".into()))?;
    Ok((program, with_crate_attributes(report, interface)?))
}

/// Publish only this crate's checked root declarations on its outermost artifact.
fn with_crate_attributes(
    report: &Report,
    interface: crate::support::crates::Interface,
) -> Result<crate::support::crates::Interface, Error> {
    let interface = report
        .package
        .loader_flags()
        .and_then(|flags| interface.with_loader_flags(flags))
        .map_err(|message| diagnostic(report, None, message.into()))?;
    match report.package.removed_features()? {
        Some(rows) => interface
            .with_removed_features(rows)
            .map_err(|message| diagnostic(report, None, message.into())),
        None => Ok(interface),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcePublication {
    LegacyFunctions,
    FunctionContracts,
    ModuleContracts,
    ModuleAvailability,
    ModuleFeaturePredicates,
    ModuleDefinitions,
    ModuleCompatibility,
    ProvidedContracts,
    ModuleCallables,
    ModuleSafety,
    ModuleConversions,
    ModuleNominals,
    CompilerOperations,
    /// Version fourteen combines node bodies and authenticated symbolic operations.
    ModuleBodyOperations,
    /// Version sixteen retains a generated async function's distinct authored signature and body.
    ModuleGeneratedBodies,
    /// Version seventeen adds checked pointer diagnostics and named callable conventions.
    ModuleCheckedCalls,
    /// The shared typed declaration and body columns under bootstrap bindings.
    BootstrapModuleBodies,
    /// Version twelve: version-ten rows plus explicit Branch/Panic CFG exits.
    ModuleBranches,
    /// Version thirteen: the version-twelve rows as stable generic body IR nodes.
    ModuleBodies,
}

/// Publish only an explicitly selected ordinary source row profile.
/// # Errors
/// Retains actual source proof, contract and artifact eligibility failures.
pub fn build_source_library_profile(
    report: &Report,
    facts: &mut Declarations,
    identity: crate::support::crates::CrateIdentity,
    prepared: crate::pipeline::Prepared,
    profile: SourcePublication,
) -> Result<
    (
        crate::lowir::program::Program,
        crate::support::crates::Interface,
    ),
    Error,
> {
    if report.package.source_core().is_none() && profile != SourcePublication::BootstrapModuleBodies
    {
        return Err(diagnostic(
            report,
            None,
            "source publication profile requires its actual SourceCore provider".into(),
        ));
    }
    let mut preparation = OrdinaryPreparation { report };
    let construction = if body::transported_originals::lazy_source_originals(report) {
        Construction::Imported(&mut preparation)
    } else if matches!(
        profile,
        SourcePublication::CompilerOperations
            | SourcePublication::ModuleBodyOperations
            | SourcePublication::ModuleGeneratedBodies
            | SourcePublication::ModuleCheckedCalls
            | SourcePublication::BootstrapModuleBodies
    ) {
        Construction::CompilerOperations
    } else {
        Construction::Complete
    };
    inspect_staged(
        report,
        facts,
        prepared,
        |facts, checked| {
            // Guest crates are not part of the host's interface, and their
            // code needs none: the session lowers them beside the host.
            let guests = report.package.has_guests()
                && crate::support::bringup::withhold("guest crates share this session");
            let source = if guests {
                None
            } else {
                withheld(
                    super::transported_source::Source::begin_publication(
                        report, facts, checked, &identity, profile,
                    )
                    .map_err(|error| report.diagnostic(error)),
                )?
            };
            let mut dependencies =
                report
                    .resolution
                    .crates
                    .as_ref()
                    .map_or_else(Vec::new, |imported| {
                        let dependencies = imported.dependencies();
                        if profile == SourcePublication::BootstrapModuleBodies
                            && !dependencies.publication_dependencies().is_empty()
                        {
                            return dependencies.publication_dependencies().to_vec();
                        }
                        dependencies
                            .aliases()
                            .iter()
                            .map(|alias| alias.identity().clone())
                            .collect::<Vec<_>>()
                    });
            dependencies.sort_unstable();
            dependencies.dedup();
            let base =
                crate::support::crates::Interface::new(identity.clone(), dependencies, Vec::new())
                    .map_err(|e| diagnostic(report, None, e.into()))?;
            facts
                .crates
                .get_or_insert_default()
                .set_identity(identity)
                .map_err(|e| diagnostic(report, None, e.into()))?;
            let roots = super::roots::exports(facts, &[])
                .map_err(|e| diagnostic(report, None, e.into()))?;
            Ok(ControlFlow::Continue((None, roots, (source, base))))
        },
        |(source, _), facts, proved, input| {
            let Some((rows, _)) = source else {
                return Ok(());
            };
            match rows.collect(facts, proved, input) {
                // The bring-up profile still lowers what it cannot publish.
                Err(message) if crate::support::bringup::withhold(message) => {
                    *source = None;
                    Ok(())
                }
                collected => collected.map_err(|e| report.body_error(input.source, e)),
            }
        },
        |facts, assembled, roots, (source, base)| {
            let program = super::build_assembled(facts, assembled, roots)
                .map_err(|e| diagnostic(report, e.node, e.message.into()))?;
            let interface = published_interface(report, facts, source, base, profile)?;
            Ok((program, with_crate_attributes(report, interface)?))
        },
        construction,
    )?
}

/// A publication step's result, or nothing once the bring-up profile withheld
/// the metadata that the step could not produce.
fn withheld<T>(result: Result<T, Error>) -> Result<Option<T>, Error> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if crate::support::bringup::withhold(&error.message) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Complete a source library's interface: its collected rows wrapped in the
/// macro table and native links, or the bare interface when the bring-up
/// profile withheld the rows.
fn published_interface(
    report: &Report,
    facts: &mut Declarations,
    source: Option<(
        super::transported_source::Source,
        Option<crate::sema::crates::authored_export::AuthoredModules>,
    )>,
    base: crate::support::crates::Interface,
    profile: SourcePublication,
) -> Result<crate::support::crates::Interface, Error> {
    let unpublished = |report: &Report| {
        crate::support::crates::Interface::new(
            base.identity().clone(),
            base.dependencies().to_vec(),
            Vec::new(),
        )
        .map_err(|e| diagnostic(report, None, e.into()))
    };
    let Some((source, modules)) = source else {
        return Ok(base);
    };
    let fallback = crate::support::bringup::selected()
        .map(|_| unpublished(report))
        .transpose()?;
    let completed = source
        .complete_publication(report, facts, base, modules, profile)
        .map_err(|error| facts.retain_error_warnings(error));
    let Some(interface) = withheld(completed)? else {
        return fallback.ok_or_else(|| {
            diagnostic(
                report,
                None,
                "withheld metadata lost its bare interface".into(),
            )
        });
    };
    // A generated exported definition is located in expanded text;
    // project it to the tokens that produced it.
    let table = crate::sema::crates::macro_table(report, &interface)
        .map_err(|error| report.diagnostic(error))?;
    let interface = match table {
        Some(macros) if interface.macros().is_none() && interface.native_links().is_none() => {
            interface
                .with_macros(macros)
                .map_err(|message| diagnostic(report, None, message.into()))?
        }
        Some(_) => {
            return Err(diagnostic(
                report,
                None,
                "source publication already wraps its macro table".into(),
            ));
        }
        None => interface,
    };
    if interface.native_links().is_some() {
        return Ok(interface);
    }
    match facts
        .foreign
        .as_deref()
        .and_then(crate::sema::foreign::Registry::native_links)
    {
        Some(plan) => interface
            .with_native_links(plan.clone())
            .map_err(|message| diagnostic(report, None, message.into())),
        None => Ok(interface),
    }
}

/// Inspect the complete checked source program without requiring an executable entry.
/// The observer cannot retain the borrowed proof or start mutable semantic queries.
/// # Errors
/// Requires source-prepared initializer validation and applies the ordinary unused
/// body, template, instance, storage, ownership, loan and alignment checks.
pub fn inspect_prepared<R>(
    report: &Report,
    facts: &mut Declarations,
    prepared: crate::pipeline::Prepared,
    inspect: impl FnOnce(&Declarations, &borrow::Checked<'_>) -> R,
) -> Result<R, Error> {
    if prepared.constants.is_none() {
        return Err(diagnostic(
            report,
            None,
            "constant inspection requires source preparation".into(),
        ));
    }
    inspect_roots(
        report,
        facts,
        super::Roots {
            entry: None,
            exports: &[],
        },
        prepared,
        |facts, assembled, _| {
            assembled.with_checked(|checked| {
                super::alignment::check(facts, checked.program())?;
                Ok(inspect(facts, checked))
            })
        },
    )?
    .map_err(|e: super::Error| diagnostic(report, e.node, e.message.into()))
}

fn inspect_roots<R>(
    report: &Report,
    facts: &mut Declarations,
    roots: super::Roots<'_>,
    prepared: crate::pipeline::Prepared,
    inspect: impl FnOnce(
        &mut Declarations,
        borrow::incremental::Assembled,
        super::roots::Selected<'_>,
    ) -> R,
) -> Result<R, Error> {
    inspect_selected(
        report,
        facts,
        prepared,
        |facts, _| {
            let exports = super::roots::exports(facts, roots.exports)
                .map_err(|e| diagnostic(report, None, e.into()))?;
            Ok((roots.entry, exports))
        },
        inspect,
    )
}

fn inspect_selected<R>(
    report: &Report,
    facts: &mut Declarations,
    prepared: crate::pipeline::Prepared,
    select: impl FnOnce(
        &mut Declarations,
        &borrow::templates::Checked<'_>,
    ) -> Result<(Option<DefId>, super::roots::Exports), Error>,
    inspect: impl FnOnce(
        &mut Declarations,
        borrow::incremental::Assembled,
        super::roots::Selected<'_>,
    ) -> R,
) -> Result<R, Error> {
    let mut preparation = OrdinaryPreparation { report };
    let construction = if body::transported_originals::lazy_source_originals(report) {
        Construction::Imported(&mut preparation)
    } else {
        Construction::ordinary(facts)
    };
    inspect_staged(
        report,
        facts,
        prepared,
        |facts, checked| {
            select(facts, checked)
                .map(|(entry, exports)| ControlFlow::Continue((entry, exports, ())))
        },
        staged_originals::ignore,
        |facts, assembled, roots, ()| inspect(facts, assembled, roots),
        construction,
    )
}

struct OrdinaryPreparation<'a> {
    report: &'a Report,
}

impl crate::sema::dispatch::Preparation for OrdinaryPreparation<'_> {
    fn with_original(
        &mut self,
        facts: &mut Declarations,
        definition: DefId,
        consume: &mut dyn FnMut(
            &Declarations,
            &crate::sema::crates::SourceOriginal<'_>,
        ) -> Result<(), Error>,
    ) -> Result<(), Error> {
        crate::sema::crates::prepare_source_original(self.report, facts, definition, 0, 0)?;
        let mut steps = 0;
        let result = {
            let view = crate::sema::crates::source_original(facts, definition, &mut steps)
                .map_err(|e| self.report.body_optional_error(None, e))?
                .ok_or_else(|| {
                    self.report.body_optional_error(
                        None,
                        "selected original has no authenticated current data view",
                    )
                })?;
            consume(facts, &view)
        };
        facts.body_work.canonical_steps = facts.body_work.canonical_steps.saturating_add(steps);
        result
    }
    fn with_closure(
        &mut self,
        facts: &mut Declarations,
        identity: crate::types::closure::ClosureId,
        consume: &mut dyn FnMut(
            &Declarations,
            &crate::sema::crates::SourceOriginal<'_>,
        ) -> Result<(), Error>,
    ) -> Result<(), Error> {
        crate::sema::crates::prepare_source_closure_original(self.report, facts, identity, 0, 0)?;
        let mut steps = 0;
        let result = {
            let view = crate::sema::crates::source_closure_original(facts, identity, &mut steps)
                .map_err(|e| self.report.body_optional_error(None, e))?
                .ok_or_else(|| {
                    self.report.body_optional_error(
                        None,
                        "selected closure original has no authenticated current data view",
                    )
                })?;
            consume(facts, &view)
        };
        facts.body_work.canonical_steps = facts.body_work.canonical_steps.saturating_add(steps);
        result
    }
    fn copy_declarations(&mut self, _facts: &mut Declarations) -> Result<(), Error> {
        Ok(())
    }
    fn prepay(
        &mut self,
        facts: &mut Declarations,
        work: usize,
        _bytes: usize,
    ) -> Result<(), Error> {
        facts.body_work.canonical_steps = facts.body_work.canonical_steps.saturating_add(work);
        Ok(())
    }
    fn prepare(
        &mut self,
        _facts: &mut Declarations,
        _dependency: crate::sema::dispatch::PreparationDependency,
    ) -> Result<(), Error> {
        Ok(())
    }
}

fn require_source_session(report: &Report, facts: &Declarations) -> Result<(), Error> {
    crate::sema::target_features::authenticate(report, facts)?;
    if let Some(catalog) = facts.source_bindings.as_deref() {
        catalog
            .require_provider_report(report)
            .map_err(|e| diagnostic(report, None, e.into()))?;
    } else if report.package.uses_source_bindings() {
        return Err(diagnostic(
            report,
            None,
            "source lowering requires its actual prepared catalog".into(),
        ));
    }
    crate::sema::compiler_items::authenticate_discriminant(report, facts)
        .map_err(|e| diagnostic(report, None, e.to_string()))?;
    crate::sema::compiler_items::authenticate_field(report, facts)
        .map_err(|e| diagnostic(report, None, e.to_string()))?;
    Ok(())
}

enum Construction<'a> {
    Complete,
    CompilerOperations,
    Imported(&'a mut dyn crate::sema::dispatch::Preparation),
    Local,
}
impl<'a> Construction<'a> {
    /// Retain the compiler-owned async operation as a checked recipe when a
    /// program is lowered in the same session as its source provider.
    fn ordinary(facts: &Declarations) -> Self {
        if facts
            .source_bindings
            .as_deref()
            .and_then(|catalog| catalog.language(LangItem::AsyncDropInPlace))
            .is_some()
        {
            Self::CompilerOperations
        } else {
            Self::Complete
        }
    }
    fn selection(&self) -> body::Selection {
        if matches!(self, Self::CompilerOperations) {
            body::Selection::CompilerOperations
        } else if matches!(self, Self::Local) {
            body::Selection::Typed
        } else {
            body::Selection::Complete
        }
    }
    fn preparation(self) -> Option<&'a mut dyn crate::sema::dispatch::Preparation> {
        match self {
            Self::Imported(service) => Some(service),
            Self::Complete | Self::CompilerOperations | Self::Local => None,
        }
    }
}

pub(crate) fn build_local_prepared(
    report: &Report,
    facts: &mut Declarations,
    entry: Option<DefId>,
    prepared: crate::pipeline::Prepared,
) -> Result<crate::lowir::program::Program, Error> {
    inspect_staged(
        report,
        facts,
        prepared,
        |facts, _| {
            let exports = super::roots::exports(facts, &[])
                .map_err(|e| diagnostic(report, None, e.into()))?;
            Ok(ControlFlow::Continue((entry, exports, ())))
        },
        staged_originals::ignore,
        |facts, assembled, roots, ()| super::build_assembled(facts, assembled, roots),
        Construction::Local,
    )?
    .map_err(|e| diagnostic(report, e.node, e.message.into()))
}

type PrepareSelection<S, R> = ControlFlow<R, (Option<DefId>, super::roots::Exports, S)>;

fn inspect_staged<S, R>(
    report: &Report,
    facts: &mut Declarations,
    mut prepared: crate::pipeline::Prepared,
    select: impl FnOnce(
        &mut Declarations,
        &borrow::templates::Checked<'_>,
    ) -> Result<PrepareSelection<S, R>, Error>,
    collect: impl FnMut(
        &mut S,
        &mut Declarations,
        &borrow::incremental::Proved,
        &body::regions::Contract,
    ) -> Result<(), Error>,
    inspect: impl FnOnce(
        &mut Declarations,
        borrow::incremental::Assembled,
        super::roots::Selected<'_>,
        S,
    ) -> R,
    construction: Construction<'_>,
) -> Result<R, Error> {
    facts
        .open_lowering_account(report)
        .map_err(|e| diagnostic(report, None, e.into()))?;
    let selection = construction.selection();
    let (templates, contexts, inputs) =
        prepare_template_inputs(report, facts, &mut prepared, selection)?;
    let templates = std::rc::Rc::new(templates);
    if !matches!(construction, Construction::Imported(_))
        && let Some(context) = &prepared.constants
    {
        context
            .templates(std::rc::Rc::clone(&templates))
            .map_err(|e| diagnostic(report, None, e.into()))?;
    }

    let custom = facts
        .destructors
        .implementations()
        .iter()
        .map(|i| i.item)
        .collect::<Vec<_>>();
    let (checked, inputs) =
        crate::pipeline::cdrop::templates(report, facts, inputs, &templates, &contexts, &custom)
            .map_err(|e| diagnostic(report, e.node, e.message))?;
    publish_closure_conditions(facts, &checked).map_err(|e| diagnostic(report, None, e.into()))?;
    publish_source_opaque_heads(report, facts, &checked)
        .map_err(|(source, message)| diagnostic(report, Some(source.into()), message.into()))?;
    facts
        .prepare_opaque_storage_located()
        .map_err(|failure| opaque_storage_error(report, facts, failure))?;
    let (entry, mut exports, mut stage) = match select(facts, &checked)? {
        ControlFlow::Break(result) => return Ok(result),
        ControlFlow::Continue(selected) => selected,
    };
    exports
        .prepare_unwind_terminators(report, facts)
        .map_err(|message| diagnostic(report, None, message))?;
    let mut roots = exports.selected(entry);
    if let Some(entry) = entry {
        roots.startup = crate::sema::entry::prepare_startup(report, facts, entry)
            .map_err(|message| diagnostic(report, None, message))?;
    }
    let mut collect = staged_originals::Binding {
        stage: &mut stage,
        callback: collect,
    };
    let mut originals = staged_originals::Context {
        checked: &checked,
        selection,
        collector: &mut collect,
        preparation: construction.preparation(),
    };
    let program = if originals.preparation.is_some() {
        let (program, ordinary) = demand::prepare_ordinary(
            report,
            facts,
            &mut originals,
            inputs,
            prepared.concrete,
            prepared.constants,
            roots.globals,
        )?;
        let service = originals.preparation.take().ok_or_else(|| {
            diagnostic(report, None, "selected original service disappeared".into())
        })?;
        let retained = checked
            .retain(std::rc::Rc::clone(&templates))
            .map_err(|e| diagnostic(report, e.node, e.message))?;
        // Proof outputs own every prepared context needed by later instances.
        drop(contexts);
        drop(templates);
        demand::materialize_selected(report, facts, roots, retained, program, &ordinary, service)?
    } else {
        demand::prepare(
            report,
            facts,
            roots,
            originals,
            inputs,
            prepared.concrete,
            prepared.constants,
        )?
    };
    let assembled = program
        .assemble()
        .map_err(|e| diagnostic(report, e.node, e.message))?;
    Ok(inspect(facts, assembled, roots, stage))
}

fn prepare_template_inputs(
    report: &Report,
    facts: &mut Declarations,
    prepared: &mut crate::pipeline::Prepared,
    selection: body::Selection,
) -> Result<
    (
        body::templates::Templates,
        borrow::templates::Contexts,
        Vec<body::regions::Contract>,
    ),
    Error,
> {
    require_source_session(report, facts)?;
    let generated = matches!(selection, body::Selection::CompilerOperations)
        .then(|| {
            facts
                .source_bindings
                .as_deref()?
                .language(LangItem::AsyncDropInPlace)
        })
        .flatten()
        .map(|declaration| declaration.definition);
    let requested = generated.is_some()
        && report
            .package
            .requested_async_drop()
            .map_err(|message| diagnostic(report, None, message.into()))?;
    if let Some(owner) = generated.filter(|_| requested) {
        facts.prepare_compiler_async_drop_shape(report, owner)?;
    }
    let mut templates =
        std::mem::take(&mut prepared.templates).finish_selected(report, facts, selection)?;
    let imported = match prepared.imported.take() {
        None if body::transported_originals::lazy_source_originals(report) => {
            body::transported_originals::build_resumable_originals(
                report,
                facts,
                &mut prepared.promotions,
            )?
        }
        imported => imported,
    };
    templates
        .attach(imported)
        .map_err(|e| diagnostic(report, None, e.into()))?;
    let untyped = body::bringup::Stubbed::untyped(report, facts);
    let dropped = |key| untyped.contains(report, facts, key);
    let mut inputs = if let Some(collector) = prepared.contracts.take() {
        collector.finish_except(facts, dropped)
    } else {
        body::regions::collect_except(facts, dropped)
    }
    .map_err(|e| diagnostic(report, None, e.into()))?
    .bodies;
    if let Some(owner) = generated {
        if requested {
            select_generated_drop_input(report, facts, owner, &mut inputs)?;
        } else {
            inputs.retain(|input| input.key != body::ir::BodyKey::Declaration(owner));
        }
    }

    body::bringup::relax(report, facts, &mut inputs);
    let mut contexts = if let Some(originals) = prepared.original_contexts.take() {
        originals
            .apply(&templates, &mut inputs)
            .map_err(|e| diagnostic(report, None, e.into()))?
    } else {
        borrow::templates::Contexts::default()
    };
    body::templates::constructors(report, facts, &mut templates, &mut inputs)?;
    body::provided::append(report, facts, &mut templates, &mut inputs)?;
    body::iterator_factories::append(report, facts, &mut templates, &mut inputs)?;
    body::promote::analyze_templates_reusing(
        report,
        facts,
        &mut templates,
        &mut prepared.promotions,
    )?;
    prepare_original_contracts(report, facts, &templates, &mut contexts, &mut inputs)?;
    Ok((templates, contexts, inputs))
}

fn select_generated_drop_input(
    report: &Report,
    facts: &Declarations,
    owner: DefId,
    inputs: &mut [body::regions::Contract],
) -> Result<(), Error> {
    use body::ir::BodyKey;
    let error = |message: &str| diagnostic(report, None, message.into());
    let family = facts
        .authored_async_family(owner)
        .map_err(error)?
        .ok_or_else(|| error("generated async drop lost its genuine source family"))?;
    let input = inputs
        .iter_mut()
        .find(|input| {
            matches!(input.key, BodyKey::Declaration(id) if id == owner)
                || input.key == BodyKey::AsyncBody(family.identity)
        })
        .ok_or_else(|| error("generated async drop lost its actual input contract"))?;
    if input.source != family.origin {
        return Err(error("generated async drop changed its actual input owner"));
    }
    input.key = BodyKey::AsyncBody(family.identity);
    input.signature = Some(family.signature);
    Ok(())
}

fn publish_closure_conditions(
    facts: &mut Declarations,
    checked: &borrow::templates::Checked<'_>,
) -> Result<(), &'static str> {
    let condition_steps = checked.visit_closure_conditions(
        &facts.types,
        &facts.lifetimes.nominal_requirements,
        &facts.lifetimes.callables,
        |identity, source, conditions| {
            facts
                .closures
                .retain_conditions(identity, source, conditions)
        },
    )?;
    facts.body_work.canonical_steps += condition_steps;
    Ok(())
}

fn publish_source_opaque_heads(
    report: &Report,
    facts: &mut Declarations,
    checked: &borrow::templates::Checked<'_>,
) -> Result<(), (crate::body::ir::BodyOrigin, &'static str)> {
    if facts.opaques.owners.is_empty() {
        return Ok(());
    }
    // A bring-up stub defines no hidden type even when its body typed: the
    // trapping body chooses none of the lifetimes its inferred type needs.
    // Its results stay opaque, as a stub's whose body did not type, and a
    // user that needs their storage fails in turn.
    let owners: crate::support::hash::HashMap<_, _> = facts
        .functions
        .iter()
        .filter(|f| facts.opaques.owners.contains_key(&f.definition))
        .filter(|f| !body::bringup::stub(report, f.node))
        .filter_map(|f| f.body.map(|body| (body, f.definition)))
        .collect();
    for proof in &checked.regions().bodies {
        let Some(source) = proof.source.source() else {
            continue;
        };
        let owner = if let body::ir::BodyKey::AsyncBody(identity) = proof.key {
            let Some(owner) = publish_async_opaque_head(report, facts, checked, proof, identity)?
            else {
                continue;
            };
            owner
        } else if let Some(&owner) = owners.get(&source) {
            owner
        } else {
            continue;
        };
        facts
            .close_opaque_results(report, owner, &proof.hidden_regions)
            .map_err(|error| (proof.source, error))?;
    }
    Ok(())
}

fn publish_async_opaque_head(
    report: &Report,
    facts: &mut Declarations,
    checked: &borrow::templates::Checked<'_>,
    proof: &borrow::regions::Body,
    identity: crate::types::opaque::OpaqueId,
) -> Result<Option<DefId>, (crate::body::ir::BodyOrigin, &'static str)> {
    let error = |reason| (proof.source, reason);
    let (original, contract, actual) = checked
        .async_body(identity)
        .ok_or_else(|| error("async publication lost its actual checked original"))?;
    let owner = body::coroutines::original(facts, &original.body).map_err(error)?;
    let function = facts
        .function_indices
        .get(&owner)
        .and_then(|&index| facts.functions.get(index))
        .filter(|function| function.definition == owner && function.body == proof.source.source())
        .ok_or_else(|| error("async publication lost its actual callable owner"))?;
    if body::bringup::stub(report, function.node) {
        return Ok(None);
    }
    if !std::ptr::eq(actual, proof) {
        return Err(error("async publication changed its actual checked family"));
    }
    // An async closure may have both a borrowing and an owning original at
    // this same source occurrence. Only the checked opaque identity selects
    // which original publishes, never the syntax key shared by both.
    crate::pipeline::OriginalInput::validate_parts_charged(facts, &original.body, contract)
        .map_err(error)?;
    let arena = checked.future_store(&facts.types).map_err(error)?;
    facts
        .infer_checked_async_future(owner, arena)
        .map_err(error)?;
    Ok(Some(owner))
}

fn opaque_storage_error(
    report: &Report,
    facts: &Declarations,
    failure: crate::sema::opaque::StorageFailure,
) -> Error {
    let source = failure.owner.and_then(|owner| {
        let function = facts
            .function_indices
            .get(&owner)
            .and_then(|&index| facts.functions.get(index))?;
        let declaration = report.resolution.definitions.get(owner.0 as usize)?;
        (function.definition == owner
            && declaration.kind == crate::resolve::model::DefKind::Function
            && declaration.node == Some(function.node))
        .then_some(function.node.into())
    });
    diagnostic(report, source, failure.message.into())
}

fn diagnostic(report: &Report, node: Option<crate::body::ir::ProofSite>, message: String) -> Error {
    report.diagnostic(report.body_optional_error(node, message))
}

fn prepare_original_contracts(
    report: &Report,
    facts: &mut Declarations,
    templates: &body::templates::Templates,
    contexts: &mut borrow::templates::Contexts,
    inputs: &mut [body::regions::Contract],
) -> Result<(), Error> {
    if facts.uses_source_copy()
        && let Some(originals) = templates.imported_originals()
    {
        if contexts.imported.is_some() {
            return Err(diagnostic(
                report,
                None,
                "imported proof inputs were prepared twice".into(),
            ));
        }
        contexts.imported = Some(Box::new(
            body::copy_requirements::ImportedInputs::build(
                facts,
                std::rc::Rc::clone(originals),
                crate::pipeline::OriginalInput::prepare_imported_template,
            )
            .map_err(|e| diagnostic(report, None, e))?,
        ));
    }
    if facts.uses_source_copy() {
        // The shared input inventory also contains concrete bodies built later.
        // Only actual original rows enter this proof; each concrete body must
        // independently prepare its carrier at dispatch before it can execute.
        let originals: crate::support::hash::HashSet<_> = templates
            .bodies
            .iter()
            .chain(&contexts.bodies.bodies)
            .map(|template| template.body.key())
            .collect();
        body::copy_requirements::originals_and_source(
            facts,
            templates
                .bodies
                .iter()
                .chain(&contexts.bodies.bodies)
                .map(|template| &template.body),
            inputs
                .iter_mut()
                .filter(|contract| originals.contains(&contract.key)),
            contexts.source.iter_mut(),
        )
        .map_err(|e| diagnostic(report, None, e))?;
    } else {
        // The existing helper stays lazy outside source mode: ordinary
        // contracts allocate no index; only an actual Required carrier opens it.
        body::copy_requirements::originals_and_source(
            facts,
            templates
                .bodies
                .iter()
                .chain(&contexts.bodies.bodies)
                .map(|template| &template.body),
            inputs.iter_mut(),
            contexts.source.iter_mut(),
        )
        .map_err(|e| diagnostic(report, None, e))?;
    }
    for input in inputs {
        input
            .prepare_outlives(&mut facts.types, &mut facts.lifetimes.nominal_requirements)
            .map_err(|e| diagnostic(report, Some(input.source.into()), e.into()))?;
    }
    Ok(())
}
