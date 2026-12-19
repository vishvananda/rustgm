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

use super::{Failure, SourceFiles};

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
    match execute(args, files) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => report(error),
    }
}

fn execute(args: Vec<OsString>, files: &dyn SourceFiles) -> Result<(), Error> {
    if args.is_empty() {
        return usage();
    }
    let mut command = command::Command::parse(command::expand_argument_files(args)?)?;
    if command.requests.help {
        return usage();
    }
    if command.requests.version {
        return query::version(command.requests.verbose);
    }
    command.read_input()?;
    if !command.prints.is_empty() {
        return query::print(&command);
    }
    unit::compile(&command, files)
}

/// The one place diagnostics are reported, so that rustc's human and JSON
/// formats can replace `RustGM`'s text here.
fn report(error: Error) -> ExitCode {
    match error {
        Error::Usage(message) => {
            eprintln!("error: {message}\n");
            ExitCode::FAILURE
        }
        // The session's own usage checks guard the hosted configuration and
        // the guests this interface writes; they are rustc usage errors here.
        Error::Compile(Failure::Usage(message)) => {
            eprintln!("error: {message}\n");
            ExitCode::FAILURE
        }
        Error::Compile(Failure::UnknownOption(option)) => {
            eprintln!("error: unknown option in the hosted configuration: {option}\n");
            ExitCode::FAILURE
        }
        Error::Compile(failure) => super::report(Err(failure)),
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
