//! Strict source export diagnostics live at the filesystem boundary.
use rustgm::{
    lower::instances::{ExportCensus, inspect_declaration_exports},
    pipeline::Prepared,
    resolve::{
        expansion::Report,
        package::{DiagnosticFile, Error},
    },
    sema::model::Declarations,
};
use std::{
    fs::OpenOptions,
    io::{self, Write},
};

pub(super) fn run(
    report: &Report,
    facts: &mut Declarations,
    prepared: Prepared,
    options: &crate::crates::Options,
    path: &str,
) -> Result<(), String> {
    if options.target_intrinsics {
        intrinsic_inventory(facts, path)
            .map_err(|error| format!("target intrinsic census {path}: {error}"))?;
        return Err(format!(
            "analysis-only target intrinsic census written to {path}; no artifacts produced"
        ));
    }
    let identity = options
        .identity()?
        .ok_or("missing export census library identity")?;
    let census = inspect_declaration_exports(report, facts, &identity, prepared)
        .map_err(|error| error.to_string())?;
    write(report, path, &census).map_err(|error| format!("export census {path}: {error}"))?;
    Err(format!(
        "analysis-only export census written to {path}; no artifacts produced"
    ))
}

fn intrinsic_inventory(facts: &Declarations, path: &str) -> io::Result<()> {
    use rustgm::support::llvm_symbols::Operation;

    let mut targets = facts
        .foreign
        .iter()
        .flat_map(|registry| registry.names().x86_intrinsics())
        .collect::<Vec<_>>();
    targets.sort_unstable_by_key(|(name, _)| *name);
    let mut output =
        io::BufWriter::new(OpenOptions::new().write(true).create_new(true).open(path)?);
    writeln!(
        output,
        "rustgm-target-intrinsics\t1\tactive-x86-llvm-declarations\tanalysis-only"
    )?;
    let count = targets.len();
    let mut unsupported = 0;
    for (name, intrinsic) in targets {
        let status = if intrinsic.operation == Operation::Unsupported {
            unsupported += 1;
            "unsupported"
        } else {
            "recognized"
        };
        writeln!(output, "{status}\t{}", crate::census::field(name))?;
    }
    writeln!(
        output,
        "summary\tchecked\t{count}\tunsupported\t{unsupported}"
    )?;
    output.flush()
}

fn write(report: &Report, path: &str, census: &ExportCensus) -> io::Result<()> {
    use crate::census::field;
    let mut output =
        io::BufWriter::new(OpenOptions::new().write(true).create_new(true).open(path)?);
    let declarations = &census.declarations;
    let assembly = &census.assembly;
    let (schema, scope) = if !census.generated.is_empty() {
        (4, "declaration-and-checked-body-census")
    } else if assembly.bodies != 0 {
        (3, "declaration-and-inline-assembly-admission")
    } else if declarations.preflight.is_empty() {
        (1, "declaration-admission")
    } else {
        (2, "declaration-admission")
    };
    writeln!(
        output,
        "rustgm-export-census\t{schema}\t{scope}\tanalysis-only"
    )?;
    for error in &declarations.preflight {
        writeln!(
            output,
            "preflight\t{}\t{}",
            field(location(report, error).as_deref().unwrap_or("unlocated")),
            field(&error.message)
        )?;
    }
    for failure in &declarations.refused {
        let error = &failure.diagnostic;
        writeln!(
            output,
            "failed\t{}\t{}\t{}\t{}\t{}",
            failure.declaration,
            failure.kind,
            field(&failure.path),
            field(location(report, error).as_deref().unwrap_or("unlocated")),
            field(&error.message)
        )?;
    }
    if assembly.bodies != 0 {
        for error in &assembly.refused {
            writeln!(
                output,
                "assembly-failed\t{}\t{}",
                field(location(report, error).as_deref().unwrap_or("unlocated")),
                field(&error.message)
            )?;
        }
        writeln!(
            output,
            "assembly-summary\tbodies\t{}\tchecked\t{}\tfailed\t{}",
            assembly.bodies,
            assembly.checked,
            assembly.refused.len()
        )?;
    }
    write_generated(report, &mut output, census)?;
    writeln!(
        output,
        "summary\tchecked\t{}\tfailed\t{}",
        declarations.checked,
        declarations.refused.len()
    )?;
    output.flush()
}

fn write_generated(
    report: &Report,
    output: &mut impl Write,
    census: &ExportCensus,
) -> io::Result<()> {
    use crate::census::field;
    if census.generated.is_empty() {
        return Ok(());
    }
    for row in &census.generated {
        writeln!(
            output,
            "generated-body\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            row.kind,
            field(
                location(report, &row.origin)
                    .as_deref()
                    .unwrap_or("unlocated")
            ),
            row.blocks,
            row.locals,
            row.values,
            row.suspensions,
            row.live,
        )?;
    }
    writeln!(
        output,
        "generated-summary\ttemplates\t{}",
        census.generated.len()
    )
}

fn location(report: &Report, error: &Error) -> Option<String> {
    match &error.file {
        DiagnosticFile::Source(file) => {
            report.package.file_paths.get(file.0 as usize).map(|path| {
                let path = path.display();
                report
                    .package
                    .unit(*file)
                    .source
                    .position(error.span.start)
                    .map_or_else(
                        |_| format!("{path}:byte-{}", error.span.start),
                        |position| format!("{path}:{}:{}", position.line, position.column),
                    )
            })
        }
        DiagnosticFile::Imported(label) => Some(format!("{label}:byte-{}", error.span.start)),
        DiagnosticFile::Unlocated => None,
    }
}
