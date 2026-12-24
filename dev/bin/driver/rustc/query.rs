//! Answers to `-V`, `-vV` and `--print`, computed by the compiler.
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::codegen::Panic;
use super::command::{Command, CrateType, Input, PrintKind};
use super::sysroot::Sysroot;
use super::{Error, TARGET};
use crate::cfg;

/// rustc 1.98.0's version lines: the language version `RustGM` implements.
/// Build scripts such as rustversion and autocfg parse them. `RustGM` has no
/// LLVM, so there is no `LLVM version` line.
const VERSION: &str = "rustc 1.98.0 (88d9e12ae 2026-08-18)";
const VERBOSE: &[(&str, &str)] = &[
    ("binary", "rustc"),
    ("commit-hash", "88d9e12ae178fab0fb5cc050a94da85685d449ea"),
    ("commit-date", "2026-08-18"),
    ("host", TARGET),
    ("release", "1.98.0"),
];

pub(super) fn version(verbose: bool) -> Result<(), Error> {
    let mut text = format!("{VERSION}\n");
    if verbose {
        for (key, value) in VERBOSE {
            text.push_str(key);
            text.push_str(": ");
            text.push_str(value);
            text.push('\n');
        }
    }
    io::stdout()
        .lock()
        .write_all(text.as_bytes())
        .map_err(|error| Error::io("writing the version", &error))
}

/// Whether `RUSTC_BOOTSTRAP` lets `crate_name` use unstable features:
/// `1` for every crate, or a comma-separated list of crate names. `-1` and
/// any other value keep the stable channel.
pub(super) fn bootstrap(crate_name: Option<&str>) -> bool {
    match std::env::var("RUSTC_BOOTSTRAP") {
        Ok(value) if value == "1" => true,
        Ok(value) => crate_name.is_some_and(|name| value.split(',').any(|entry| entry == name)),
        Err(_) => false,
    }
}

/// The cfg table the crate is evaluated with: the target table, `--cfg`,
/// the panic strategy, debug assertions, overflow checks and the
/// `proc-macro` crate type.
pub(super) fn configuration(command: &Command) -> Result<cfg::Options, Error> {
    let mut options = cfg::Options::default();
    options.unwind = command.codegen.panic == Panic::Unwind;
    options.build.debug_assertions = command.codegen.debug_assertions();
    options.overflow_checks = command.codegen.overflow_checks();
    options.build.proc_macro = command.crate_types().contains(&CrateType::ProcMacro);
    if command.test {
        options
            .define_expansion("test".into(), command.edition())
            .map_err(Error::usage)?;
    }
    for setting in &command.cfgs {
        options
            .define_expansion(setting.clone(), command.edition())
            .map_err(|message| {
                Error::usage(format!(
                    "invalid `--cfg` argument: `{}` ({message})",
                    setting.to_string_lossy()
                ))
            })?;
    }
    Ok(options)
}

/// The name rustc gives the output of one crate type.
pub(super) fn file_name(kind: CrateType, command: &Command) -> Result<String, Error> {
    let extra = &command.codegen.extra_filename;
    let name = command.crate_name()?;
    Ok(match kind {
        CrateType::Bin => format!("{}{extra}", command.output_stem()?),
        CrateType::Rlib => format!("lib{name}{extra}.rlib"),
        CrateType::Dylib | CrateType::Cdylib | CrateType::ProcMacro => {
            format!("lib{name}{extra}.so")
        }
        CrateType::Staticlib => format!("lib{name}{extra}.a"),
    })
}

/// rustc reads the input for the requests that name the crate.
fn check_input(command: &Command) -> Result<(), Error> {
    match &command.input {
        Some(Input::File(path)) => std::fs::metadata(path)
            .map(|_| ())
            .map_err(|error| Error::usage(format!("couldn't read `{}`: {error}", path.display()))),
        Some(Input::Stdin) => Ok(()),
        None => Err(Error::usage("no input filename given")),
    }
}

fn answer(kind: PrintKind, command: &Command) -> Result<String, Error> {
    let mut lines = Vec::new();
    match kind {
        PrintKind::Cfg => {
            let nightly = bootstrap(command.crate_name.as_deref());
            lines = configuration(command)?.printed(nightly);
        }
        PrintKind::CrateName => {
            check_input(command)?;
            lines.push(command.crate_name()?);
        }
        PrintKind::FileNames => {
            check_input(command)?;
            let types = command.crate_types();
            match (&command.output, types.as_slice()) {
                (Some(output), [_]) => lines.push(
                    output
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ),
                _ => {
                    for kind in types {
                        lines.push(file_name(kind, command)?);
                    }
                }
            }
        }
        PrintKind::HostTuple => lines.push(TARGET.into()),
        PrintKind::SplitDebuginfo => {
            lines.extend(["off", "packed", "unpacked"].map(str::to_owned));
        }
        PrintKind::Sysroot => {
            let sysroot = Sysroot::find(command.sysroot.as_deref())?;
            lines.push(sysroot.root().display().to_string());
        }
        PrintKind::TargetFeatures => {
            lines.push("Features supported by rustc for this target:".into());
            let mut features: Vec<&str> = crate::names::x86_target_features()
                .chain(std::iter::once("crt-static"))
                .collect();
            features.sort_unstable();
            for name in features {
                lines.push(format!("    {name:<31} - Target feature `{name}`."));
            }
        }
        PrintKind::TargetLibdir => {
            let sysroot = Sysroot::find(command.sysroot.as_deref())?;
            lines.push(sysroot.target_libdir().display().to_string());
        }
    }
    Ok(lines_text(&lines))
}

/// `lines`, each ended by a newline.
pub(super) fn lines_text(lines: &[String]) -> String {
    let mut text = String::new();
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// Answer each `--print` request in order, on standard output or in its file.
pub(super) fn print(command: &Command) -> Result<(), Error> {
    let mut stdout = Vec::new();
    for (kind, path) in &command.prints {
        let text = answer(*kind, command)?;
        match path {
            Some(path) => write_file(path, &text)?,
            None => stdout.extend_from_slice(text.as_bytes()),
        }
    }
    io::stdout()
        .lock()
        .write_all(&stdout)
        .map_err(|error| Error::io("writing the print requests", &error))
}

fn write_file(path: &Path, text: &str) -> Result<(), Error> {
    std::fs::write(path, text).map_err(|error| {
        Error::io(
            format_args!("writing {}", PathBuf::from(path).display()),
            &error,
        )
    })
}
