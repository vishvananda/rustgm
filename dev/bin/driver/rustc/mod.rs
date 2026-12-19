//! rustc's interface (PA46): every command line without a course mode.
//!
//! Cargo, build scripts and people call `rustgm` as they call rustc 1.98.
//! Queries are answered from the compiler's own tables. Each unit is one
//! in-process source-graph session over the hosted std graph, its
//! dependencies' recipes and the crate: a library is checked and leaves a
//! recipe at each output rustc would write, a program is linked by the
//! host, and a procedural-macro crate builds its host. Every option of the
//! census that is not implemented fails with an error that names it.
mod codegen;
mod command;
mod diagnostic;
mod link;
mod macro_host;
mod query;
mod recipe;
mod session;
mod sysroot;
mod unit;

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;

use super::{Failure, SourceFiles};
use diagnostic::Emitter;

pub(super) const TARGET: &str = "x86_64-unknown-linux-gnu";

/// Why an invocation failed. Every failure exits with status 1, as rustc's
/// do, except an internal error of the compiler (86).
pub(super) enum Error {
    // A usage, input or output error, reported as `error: MESSAGE`.
    Usage(String),
    // A compile error, reported by the shared diagnostic path.
    Compile(Failure),
}

impl Error {
    fn usage(message: impl Into<String>) -> Self {
        Self::Usage(message.into())
    }

    /// A census entry that a later PA46 step implements.
    fn later(option: &str) -> Self {
        Self::Usage(format!("{option} is not supported by RustGM yet"))
    }

    /// A census entry that waits for separate compilation.
    fn stage_b(option: &str) -> Self {
        Self::Usage(format!(
            "{option} is not supported by RustGM yet: it needs separate compilation"
        ))
    }

    /// A census entry `RustGM` rejects.
    fn rejected(option: &str, reason: &str) -> Self {
        Self::Usage(format!("{option} is not supported by RustGM: {reason}"))
    }

    fn io(context: impl std::fmt::Display, error: &io::Error) -> Self {
        Self::Usage(format!("{context}: {error}"))
    }

    #[cfg(test)]
    fn message(&self) -> String {
        match self {
            Self::Usage(message) => message.clone(),
            Self::Compile(_) => "compile error".into(),
        }
    }
}

pub(super) fn run(args: Vec<OsString>, files: &dyn SourceFiles) -> ExitCode {
    if args.is_empty() {
        return finish(usage(), &Emitter::early());
    }
    // Errors in the command line itself are written in the human format,
    // as rustc writes them before it knows the format asked for.
    let command = command::expand_argument_files(args).and_then(command::Command::parse);
    let mut command = match command {
        Ok(command) => command,
        Err(error) => return report(error, &Emitter::early()),
    };
    let emitter = Arc::new(Emitter::new(&command));
    let result = execute(&mut command, files, &emitter);
    finish(result, &emitter)
}

fn finish(result: Result<(), Error>, emitter: &Emitter) -> ExitCode {
    match result {
        Ok(()) => {
            emitter.summary();
            ExitCode::SUCCESS
        }
        Err(error) => report(error, emitter),
    }
}

fn execute(
    command: &mut command::Command,
    files: &dyn SourceFiles,
    emitter: &Arc<Emitter>,
) -> Result<(), Error> {
    if command.requests.help {
        return usage();
    }
    if command.requests.version {
        return query::version(command.requests.verbose);
    }
    command.read_input()?;
    emitter.read_input(command);
    if !command.prints.is_empty() {
        return query::print(command);
    }
    unit::compile(command, files, emitter)
}

/// The one place errors are reported, in the format the command line asks
/// for. A usage error stands alone, as rustc's do; a compile error ends
/// with rustc's summary.
fn report(error: Error, emitter: &Emitter) -> ExitCode {
    let failure = match error {
        Error::Usage(message) => {
            emitter.error(&message);
            return ExitCode::FAILURE;
        }
        Error::Compile(failure) => failure,
    };
    let internal = failure.is_internal();
    match &failure {
        // The session's own usage checks guard the hosted configuration and
        // the guests this interface writes; they are rustc usage errors here.
        Failure::Usage(message) => {
            emitter.error(message);
            return ExitCode::FAILURE;
        }
        Failure::UnknownOption(option) => {
            emitter.error(&format!(
                "unknown option in the hosted configuration: {option}"
            ));
            return ExitCode::FAILURE;
        }
        Failure::Unimplemented => {
            emitter.error("the requested compiler mode has yet to be implemented");
            return ExitCode::from(86);
        }
        Failure::SourceUnit(name, error) => {
            let described = error.to_string();
            located(
                emitter,
                &described,
                error.message(),
                error.source_position(),
                Some(name),
            );
        }
        Failure::Expansion(error) => {
            let described = error.to_string();
            located(
                emitter,
                &described,
                error.message(),
                error.source_position(),
                None,
            );
        }
        Failure::Names(error) => {
            let described = error.to_string();
            located(
                emitter,
                &described,
                error.message(),
                error.source_position(),
                None,
            );
        }
        Failure::Diagnostic(error) => emitter.source_error(
            error.message,
            Some(crate::names::SourcePosition {
                file: 0,
                offset: error.offset,
                path: None,
            }),
            None,
        ),
        Failure::Source(error) => emitter.error(&format!("reading source: {error}")),
        Failure::Read(error) => emitter.error(&format!("reading source: {error}")),
        Failure::Metadata(error) => emitter.error(&format!("metadata: {error}")),
        Failure::MetadataVersion(error) => emitter.error(error),
        Failure::Write(mode, error) => emitter.error(&format!("writing {mode}: {error}")),
        Failure::TargetCensus(path) => emitter.error(&format!(
            "analysis-only target intrinsic census written to {}",
            path.display()
        )),
    }
    emitter.summary();
    if internal {
        ExitCode::from(86)
    } else {
        ExitCode::FAILURE
    }
}

/// A compile error: at its source position when it has one, else as
/// `RustGM` describes it, an internal error included.
fn located(
    emitter: &Emitter,
    described: &str,
    message: &str,
    position: Option<crate::names::SourcePosition<'_>>,
    crate_name: Option<&String>,
) {
    if position.is_some() {
        emitter.source_error(message, position, crate_name.map(String::as_str));
    } else {
        emitter.error(described);
    }
}

const USAGE: &str = "\
Usage: rustgm [OPTIONS] INPUT

RustGM accepts rustc 1.98's stable command line for x86_64-unknown-linux-gnu.
Course modes (--emit-MODE, --count-MODE) select RustGM's own views instead.

Options:
    -h, --help          Display this message
        --cfg SPEC      Configure the compilation environment
        --check-cfg SPEC
                        Provide list of expected cfgs for checking
    -L [KIND=]PATH      Add a directory to the library search path
    -l [KIND[:MODIFIERS]=]NAME[:RENAME]
                        Link the generated crate to the native library NAME
        --crate-type bin|lib|rlib|proc-macro
                        Comma separated list of types of crates to emit
        --crate-name NAME
                        Specify the name of the crate being built
        --edition 2015|2018|2021|2024
                        Specify which edition of the compiler to use
        --emit TYPE[=FILE]
                        Comma separated list of types of output to emit:
                        dep-info, metadata, link, llvm-ir (RustGM's LowIR)
        --print INFO[=FILE]
                        cfg, crate-name, file-names, host-tuple,
                        split-debuginfo, sysroot, target-libdir
    -g                  Equivalent to -C debuginfo=2
    -O                  Equivalent to -C opt-level=3
    -o FILENAME         Write output to FILENAME
        --out-dir DIR   Write output to compiler-chosen filename in DIR
        --target TARGET Target tuple; only x86_64-unknown-linux-gnu
    -A, --allow LINT    Set lint allowed
    -W, --warn LINT     Set lint warnings
        --force-warn LINT
                        Set lint force-warn
    -D, --deny LINT     Set lint denied
    -F, --forbid LINT   Set lint forbidden
        --cap-lints LEVEL
                        Set the most restrictive lint level
    -C, --codegen OPT[=VALUE]
                        Set a codegen option
    -V, --version       Print version info and exit
    -v, --verbose       Use verbose output
        --extern NAME[=PATH]
                        Specify where an external library is located
        --sysroot PATH  Override the RustGM sysroot
        --error-format human|json|short
        --json CONFIG   Configure the JSON output of the compiler
        --color auto|always|never
        --diagnostic-width WIDTH
    @path               Read newline separated options from `path`
";

fn usage() -> Result<(), Error> {
    io::stdout()
        .lock()
        .write_all(USAGE.as_bytes())
        .map_err(|error| Error::io("writing the usage text", &error))
}
