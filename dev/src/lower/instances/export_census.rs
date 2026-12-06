//! Observe checked declarations and body rows at the source publication boundary.
use super::{Construction, Declarations, Error, Report, diagnostic, inspect_staged};
use crate::{
    body::ir::{Body, Owner},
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
    pub generated: Vec<GeneratedTemplate>,
}

/// Inline instructions in checked source templates, before any rows are emitted.
#[derive(Default)]
pub struct AssemblyCensus {
    pub bodies: usize,
    pub checked: usize,
    pub refused: Vec<Error>,
}

/// A checked authored template and the size of its suspension contract.
pub struct GeneratedTemplate {
    pub origin: Error,
    pub kind: &'static str,
    pub blocks: usize,
    pub locals: usize,
    pub values: usize,
    pub suspensions: usize,
    pub live: usize,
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
            let mut census = ExportCensus {
                declarations,
                assembly: AssemblyCensus::default(),
                generated: Vec::new(),
            };
            census
                .inspect_templates(report, facts, checked, &mut stage)
                .map_err(|message| diagnostic(report, None, message.into()))?;
            Ok(ControlFlow::Break(census))
        },
        |never, _, _, _| match *never {},
        |_, _, _, never| match never {},
        Construction::CompilerOperations,
    )
}

impl ExportCensus {
    fn inspect_templates(
        &mut self,
        report: &Report,
        facts: &Declarations,
        checked: &Checked<'_>,
        stage: &mut Stage,
    ) -> Result<(), &'static str> {
        for body in checked.source_bodies() {
            stage.charge(1)?;
            if body.assembly.is_some() {
                self.assembly.inspect(report, facts, body, stage)?;
            }
            if let Some(row) = GeneratedTemplate::observe(report, facts, checked, body, stage)? {
                stage.reserve(2 * size_of::<GeneratedTemplate>())?;
                self.generated.push(row);
            }
        }
        Ok(())
    }
}

impl AssemblyCensus {
    fn inspect(
        &mut self,
        report: &Report,
        facts: &Declarations,
        body: &Body,
        stage: &mut Stage,
    ) -> Result<(), &'static str> {
        self.bodies += 1;
        visit_assembly_admission(stage, facts, body, |stage, instruction, result| {
            self.checked += 1;
            if let Err(message) = result {
                stage.reserve(2 * size_of::<Error>() + message.len())?;
                let site = body.diagnostic_site(instruction.site);
                self.refused
                    .push(diagnostic(report, Some(site), message.into()));
            }
            Ok(())
        })
    }
}

impl GeneratedTemplate {
    fn observe(
        report: &Report,
        facts: &Declarations,
        checked: &Checked<'_>,
        body: &Body,
        stage: &mut Stage,
    ) -> Result<Option<Self>, &'static str> {
        let (kind, suspensions, live) = match body.owner {
            Owner::AsyncBody { identity, .. } => {
                let points = checked
                    .await_points(identity)
                    .ok_or("export census lost the checked await points")?;
                stage.charge(points.len())?;
                let live = points.iter().map(|point| point.live_after.len()).sum();
                ("async", points.len(), live)
            }
            Owner::GeneratorBody { generator, .. } => {
                let block = facts
                    .generated_resumable(generator)
                    .ok_or("export census lost the authored generator protocol")?;
                let kind = if block.iteration().is_some() {
                    "generator"
                } else {
                    "coroutine"
                };
                let points = checked.yield_points(&facts.types, body.key())?;
                stage.charge(points.len())?;
                let live = points.iter().map(|point| point.live_after.len()).sum();
                (kind, points.len(), live)
            }
            _ => return Ok(None),
        };
        let origin = diagnostic(
            report,
            Some(body.diagnostic_site(body.root_site())),
            "checked generated template".into(),
        );
        Ok(Some(Self {
            origin,
            kind,
            blocks: body.blocks.len(),
            locals: body.locals.len(),
            values: body.values.len(),
            suspensions,
            live,
        }))
    }
}
