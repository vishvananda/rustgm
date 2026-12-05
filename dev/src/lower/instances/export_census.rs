//! Observe v14 declaration and inline assembly admission at the publication boundary.
use super::{Construction, Declarations, Error, Report, diagnostic, inspect_staged};
use crate::{
    borrow::templates::Checked,
    lower::transported_source::visit_assembly_admission,
    pipeline::Prepared,
    sema::crates::authored_export::{self, Stage},
    support::crates::CrateIdentity,
};
pub use authored_export::{DeclCensus, DeclFailure};
use std::{convert::Infallible, ops::ControlFlow};

pub struct ExportCensus {
    pub declarations: DeclCensus,
    pub assembly: AssemblyCensus,
}

/// Inline instructions in checked source templates, before any rows are emitted.
#[derive(Default)]
pub struct AssemblyCensus {
    pub bodies: usize,
    pub checked: usize,
    pub refused: Vec<Error>,
}

/// Census v14 declaration and inline assembly admission after template checks.
/// # Errors
/// Propagates the ordinary proof, preflight and budget errors.
pub fn inspect_declaration_exports(
    report: &Report,
    facts: &mut Declarations,
    identity: &CrateIdentity,
    prepared: Prepared,
) -> Result<ExportCensus, Error> {
    inspect_staged::<Infallible, _>(
        report,
        facts,
        prepared,
        |facts, checked| {
            let mut preflight = Vec::new();
            let mut observe = |result: Result<(), Error>| match result {
                Err(error) if report.package.has_guests() => {
                    preflight.push(error);
                    Ok(())
                }
                other => other,
            };
            observe(facts.require_deprecated_safe_transport())?;
            observe(authored_export::prepare_inherent_constants(
                report, facts, identity, false,
            ))?;
            let (declarations, mut stage) = DeclCensus::collect(report, facts, identity, preflight)
                .map_err(|message| diagnostic(report, None, message.into()))?;
            let assembly = AssemblyCensus::collect(report, facts, checked, &mut stage)
                .map_err(|message| diagnostic(report, None, message.into()))?;
            Ok(ControlFlow::Break(ExportCensus {
                declarations,
                assembly,
            }))
        },
        |never, _, _, _| match *never {},
        |_, _, _, never| match never {},
        Construction::CompilerOperations,
    )
}

impl AssemblyCensus {
    fn collect(
        report: &Report,
        facts: &Declarations,
        checked: &Checked<'_>,
        stage: &mut Stage,
    ) -> Result<Self, &'static str> {
        let mut census = Self::default();
        for body in checked.source_bodies() {
            stage.charge(1)?;
            if body.assembly.is_none() {
                continue;
            }
            census.bodies += 1;
            visit_assembly_admission(stage, facts, body, |stage, instruction, result| {
                census.checked += 1;
                if let Err(message) = result {
                    stage.reserve(2 * size_of::<Error>() + message.len())?;
                    let site = body.diagnostic_site(instruction.site);
                    census
                        .refused
                        .push(diagnostic(report, Some(site), message.into()));
                }
                Ok(())
            })?;
        }
        Ok(census)
    }
}
