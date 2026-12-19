//! Units without a course mode: libraries, programs, procedural-macro crates
//! and build-script probes.
//!
//! Each is one in-process source-graph session (`session.rs`) over the
//! hosted std graph, the crate's recipe closure and the crate. A library is
//! checked and leaves its recipe at each library output name; a program is
//! linked (`link.rs`); a macro crate leaves its recipe at the `.so`, naming
//! the interface and host it built (`macro_host.rs`). The session writes the
//! crate's dep-info as its expansion read it.
use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::Error;
use super::command::{Command, CrateType, EmitKind, Input, LintLevel};
use super::link::{self, Image, Natives};
use super::macro_host;
use super::query;
use super::recipe::{Closure, Recipe, RecipeKind};
use super::session::{Plan, STDIN, Stdin, Unit};
use super::sysroot::Sysroot;
use crate::driver::source_graph::{Built, LintCap, Lints, Profile};
use crate::driver::{DepInfo, LintSetting, Reads, SourceFiles};
use crate::fasthash::HashSet;
use crate::names;
use crate::syntax::configuration::Level;

/// The crates every guest reaches by name, as rustc's sysroot provides them.
const SYSROOT_CRATES: &[&str] = &["core", "alloc", "std", "proc_macro"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Library,
    Program,
    ProcMacro,
}

fn unit_kind(command: &Command) -> Result<Kind, Error> {
    let types = command.crate_types();
    for kind in &types {
        match kind {
            CrateType::Dylib => return Err(Error::stage_b("--crate-type dylib")),
            CrateType::Cdylib => return Err(Error::stage_b("--crate-type cdylib")),
            CrateType::Staticlib => return Err(Error::stage_b("--crate-type staticlib")),
            CrateType::Bin | CrateType::Rlib | CrateType::ProcMacro => {}
        }
    }
    match types.as_slice() {
        [CrateType::Rlib] => Ok(Kind::Library),
        [CrateType::Bin] => Ok(Kind::Program),
        [CrateType::ProcMacro] => Ok(Kind::ProcMacro),
        _ => Err(Error::later("more than one --crate-type in one invocation")),
    }
}

/// Where one emitted file goes: a path, or standard output.
enum Destination {
    File(PathBuf),
    Stdout,
}

/// rustc's output names (`--emit KIND=PATH`, `-o`, `--out-dir`, the crate
/// name and `-C extra-filename`), in rustc's notification order.
fn outputs(command: &Command, kind: Kind) -> Result<Vec<(EmitKind, Destination)>, Error> {
    let emits = command.emits();
    let single = emits.len() == 1;
    if command.output.is_some() && !single {
        eprintln!(
            "warning: due to multiple output types requested, the explicitly specified output \
             file name will be adapted for each output type\n"
        );
    }
    let extra = &command.codegen.extra_filename;
    let (folder, stem) = match &command.output {
        Some(output) => (
            output.parent().map(Path::to_owned).unwrap_or_default(),
            output
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ),
        None => (
            command.out_dir.clone().unwrap_or_default(),
            format!("{}{extra}", command.output_stem()?),
        ),
    };
    let link_type = match kind {
        Kind::Library => CrateType::Rlib,
        Kind::Program => CrateType::Bin,
        Kind::ProcMacro => CrateType::ProcMacro,
    };
    let mut files = Vec::new();
    for order in [
        EmitKind::DepInfo,
        EmitKind::Metadata,
        EmitKind::LlvmIr,
        EmitKind::Link,
    ] {
        let Some((emit, explicit)) = emits.iter().find(|(emit, _)| *emit == order) else {
            continue;
        };
        let destination = match (explicit, &command.output) {
            (Some(path), _) if path.as_os_str() == "-" => {
                if *emit != EmitKind::LlvmIr {
                    return Err(Error::usage(
                        "only --emit=llvm-ir can be written to standard output",
                    ));
                }
                Destination::Stdout
            }
            (Some(path), _) => Destination::File(path.clone()),
            (None, Some(output)) if single => Destination::File(output.clone()),
            (None, _) => Destination::File(folder.join(match emit {
                EmitKind::DepInfo => format!("{stem}.d"),
                EmitKind::Metadata => format!("lib{stem}.rmeta"),
                EmitKind::LlvmIr => format!("{stem}.ll"),
                EmitKind::Link => query::file_name(link_type, command)?,
            })),
        };
        files.push((*emit, destination));
    }
    Ok(files)
}

fn lint_settings(command: &Command) -> Lints {
    let cap = match command.cap_lints {
        None | Some(LintLevel::Deny | LintLevel::Forbid) => None,
        Some(LintLevel::Allow) => Some(LintCap::Allow),
        Some(LintLevel::Warn | LintLevel::ForceWarn) => Some(LintCap::Warn),
    };
    let levels: Vec<LintSetting> = command
        .lints
        .iter()
        .map(|(level, name)| {
            let level = match level {
                LintLevel::Allow => Level::Allow,
                LintLevel::Warn | LintLevel::ForceWarn => Level::Warn,
                LintLevel::Deny => Level::Deny,
                LintLevel::Forbid => Level::Forbid,
            };
            (name.replace('-', "_").into_boxed_str(), level)
        })
        .collect();
    Lints {
        cap,
        levels: levels.into_boxed_slice(),
    }
}

/// The variables the crate's expansion read that were set, once each in
/// name order: what rustc's dep-info records, and all a later session that
/// compiles the crate again may see.
fn read_environment(reads: Option<&Reads>) -> Vec<(String, String)> {
    let mut seen = HashSet::default();
    let mut variables: Vec<(String, String)> = reads
        .into_iter()
        .flat_map(|reads| &reads.variables)
        .filter(|(name, _)| seen.insert(name.clone()))
        .filter_map(|(name, value)| Some((name.clone(), value.clone()?)))
        .collect();
    variables.sort_unstable();
    variables
}

/// The native-link plan of a program: its own `-L` and `-l`, then each
/// library's from the closest dependency to the farthest.
fn natives(command: &Command, closure: &Closure) -> Natives {
    let mut natives = Natives::default();
    let recipes = closure.libraries.iter().rev().map(|(_, recipe)| recipe);
    for search in command
        .search
        .iter()
        .chain(recipes.clone().flat_map(|recipe| &recipe.search))
    {
        natives.search(search);
    }
    for library in command
        .libraries
        .iter()
        .chain(recipes.flat_map(|recipe| &recipe.libraries))
    {
        natives.library(library);
    }
    natives
}

/// The crate's root as given: a file, or standard input under rustc's name
/// for it.
fn root(command: &Command) -> Result<(PathBuf, Option<Vec<u8>>), Error> {
    match &command.input {
        Some(Input::File(path)) => {
            std::fs::metadata(path).map_err(|error| {
                Error::usage(format!("couldn't read `{}`: {error}", path.display()))
            })?;
            Ok((path.clone(), None))
        }
        Some(Input::Stdin) => Ok((
            PathBuf::from(STDIN),
            Some(command.stdin.clone().unwrap_or_default()),
        )),
        None => Err(Error::usage("no input filename given")),
    }
}

/// The unit's own recipe, before its session reads the environment.
fn describe(command: &Command, kind: Kind, root: PathBuf) -> Result<Recipe, Error> {
    let crate_name = command.crate_name()?;
    let mut externs = Vec::new();
    for (alias, path) in &command.externs {
        match path {
            Some(path) => externs.push((
                alias.clone(),
                std::path::absolute(path).unwrap_or_else(|_| path.clone()),
            )),
            None if SYSROOT_CRATES.contains(&alias.as_str()) => {}
            None => {
                return Err(Error::usage(format!(
                    "can't find crate for `{alias}`: an --extern without a path names a sysroot crate"
                )));
            }
        }
    }
    let cfgs = command
        .cfgs
        .iter()
        .map(|cfg| {
            cfg.to_str()
                .map(str::to_owned)
                .ok_or_else(|| Error::usage("a --cfg is not valid UTF-8"))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(Recipe {
        kind: if kind == Kind::ProcMacro {
            RecipeKind::ProcMacro
        } else {
            RecipeKind::Library
        },
        unit: format!("{crate_name}{}", command.codegen.extra_filename),
        stable: !query::bootstrap(Some(&crate_name)),
        crate_name,
        edition: command.edition(),
        root,
        directory: std::env::current_dir()
            .and_then(std::fs::canonicalize)
            .map_err(|error| Error::io("reading the working directory", &error))?,
        debug_assertions: command.codegen.debug_assertions(),
        overflow_checks: command.codegen.overflow_checks(),
        cfgs,
        environment: Vec::new(),
        externs,
        search: command.search.clone(),
        libraries: command.libraries.clone(),
        host: None,
    })
}

/// The crate's dep-info, with a rule for each file the unit writes in
/// rustc's order of output types: dep-info, link, LLVM IR, metadata.
fn dep_info(command: &Command, outputs: &[(EmitKind, Destination)]) -> Option<DepInfo> {
    let targets: Vec<PathBuf> = [
        EmitKind::DepInfo,
        EmitKind::Link,
        EmitKind::LlvmIr,
        EmitKind::Metadata,
    ]
    .iter()
    .filter_map(|kind| {
        outputs
            .iter()
            .find_map(|(emit, destination)| match destination {
                Destination::File(path) if emit == kind => Some(path.clone()),
                _ => None,
            })
    })
    .collect();
    // rustc names the files of a crate given by a relative path relative
    // to the working directory, as Cargo gives its workspace members.
    let relative_to = match &command.input {
        Some(Input::File(path)) if path.is_relative() => {
            std::env::current_dir().and_then(std::fs::canonicalize).ok()
        }
        _ => None,
    };
    let path = outputs
        .iter()
        .find_map(|(emit, destination)| match (emit, destination) {
            (EmitKind::DepInfo, Destination::File(path)) => Some(path.clone()),
            _ => None,
        })?;
    Some(DepInfo {
        path,
        targets,
        relative_to,
    })
}

fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".rustgm-partial");
    let partial = PathBuf::from(partial);
    std::fs::write(&partial, bytes)
        .and_then(|()| std::fs::rename(&partial, path))
        .map_err(|error| Error::io(format_args!("writing {}", path.display()), &error))
}

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn emit_name(emit: EmitKind) -> &'static str {
    match emit {
        EmitKind::DepInfo => "dep-info",
        EmitKind::Metadata => "metadata",
        EmitKind::LlvmIr => "llvm-ir",
        EmitKind::Link => "link",
    }
}

/// Compile one unit without a course mode.
pub(super) fn compile(command: &Command, files: &dyn SourceFiles) -> Result<(), Error> {
    let kind = unit_kind(command)?;
    if command.test {
        return Err(Error::later("--test"));
    }
    if command.codegen.prefer_dynamic && kind != Kind::ProcMacro {
        return Err(Error::stage_b("-C prefer-dynamic"));
    }
    let outputs = outputs(command, kind)?;
    let linked = outputs.iter().any(|(emit, _)| *emit == EmitKind::Link);
    if linked && kind == Kind::Program && outputs.iter().any(|(emit, _)| *emit == EmitKind::LlvmIr)
    {
        return Err(Error::later(
            "--emit=llvm-ir together with a linked program",
        ));
    }
    let (root, stdin) = root(command)?;
    let mut recipe = describe(command, kind, root)?;
    let closure = Closure::new(&recipe.externs)?;
    // The crate's own cfg table must parse before the session starts.
    query::configuration(command)?;
    let sysroot = Sysroot::find(command.sysroot.as_deref())?;
    let unit = Unit {
        recipe: &recipe,
        profile: Profile {
            debug_assertions: recipe.debug_assertions,
            overflow_checks: Some(recipe.overflow_checks),
            proc_macro: kind == Kind::ProcMacro,
            lints: Some(lint_settings(command)),
            closed_environment: false,
        },
        dep_info: dep_info(command, &outputs),
    };
    let link_output = outputs
        .iter()
        .find_map(|(emit, destination)| match destination {
            Destination::File(path) if *emit == EmitKind::Link => Some(path.clone()),
            _ => None,
        });
    let image = |output| Image {
        output,
        level: command.codegen.object_level(),
        natives: natives(command, &closure),
        settings: &command.codegen.link,
    };
    let stdin_files;
    let files: &dyn SourceFiles = match stdin {
        Some(bytes) => {
            stdin_files = Stdin { files, bytes };
            &stdin_files
        }
        None => files,
    };
    let (built, program, host) = match (kind, &link_output) {
        (Kind::ProcMacro, Some(output)) => {
            let (host, built) =
                macro_host::build(command, files, &sysroot, &closure, unit, image(output))?;
            (built, None, Some(host))
        }
        (Kind::Program, Some(output)) => {
            let (invocation, _) = Plan {
                hosted: sysroot.hosted(command.codegen.panic)?,
                closure: &closure,
                unit,
                added: Vec::new(),
                library: false,
                arguments: Vec::new(),
            }
            .invocation()?;
            (
                link::program(&invocation, files, &sysroot, image(output))?,
                None,
                None,
            )
        }
        _ => {
            let (built, program) = check(command, files, &sysroot, &closure, unit, kind)?;
            (built, program, None)
        }
    };
    recipe.environment = read_environment(built.reads.as_ref());
    recipe.host = host;
    write_outputs(
        command,
        &outputs,
        &recipe,
        kind == Kind::Program && linked,
        program,
    )
}

/// A check session: every crate expands, checks and lowers, and the unit's
/// own program is kept for `--emit=llvm-ir`.
fn check(
    command: &Command,
    files: &dyn SourceFiles,
    sysroot: &Sysroot,
    closure: &Closure,
    unit: Unit<'_>,
    kind: Kind,
) -> Result<(Built, Option<(names::Program, names::LibraryIdentity)>), Error> {
    let (invocation, _) = Plan {
        hosted: sysroot.hosted(command.codegen.panic)?,
        closure,
        unit,
        added: Vec::new(),
        library: kind != Kind::Program,
        arguments: Vec::new(),
    }
    .invocation()?;
    let mut last = None;
    let built = invocation
        .compile_source_graph(files, |program, _| {
            last = Some(program);
            Ok(())
        })
        .map_err(Error::Compile)?;
    Ok((built, last.zip(invocation.final_identity())))
}

fn write_outputs(
    command: &Command,
    outputs: &[(EmitKind, Destination)],
    recipe: &Recipe,
    // The link destination already holds the program.
    linked_program: bool,
    program: Option<(names::Program, names::LibraryIdentity)>,
) -> Result<(), Error> {
    let text = recipe.render()?;
    let mut program = program;
    for (emit, destination) in outputs {
        match (emit, destination) {
            // The session wrote the dep-info as the crate's expansion read it.
            (EmitKind::DepInfo, _) => {}
            (EmitKind::Link, _) if linked_program => {}
            (EmitKind::Metadata | EmitKind::Link, Destination::File(path)) => {
                write_atomically(path, text.as_bytes())?;
            }
            (EmitKind::LlvmIr, destination) => {
                let (unit, identity) = program
                    .take()
                    .ok_or_else(|| Error::usage("the session produced no LowIR for the crate"))?;
                let mut bytes = Vec::new();
                let mut writer = names::UnitWriter::new(&mut bytes);
                writer
                    .write(unit, &identity)
                    .and_then(|()| writer.finish())
                    .map_err(|error| Error::io("writing LowIR", &error))?;
                match destination {
                    Destination::File(path) => write_atomically(path, &bytes)?,
                    Destination::Stdout => io::stdout()
                        .lock()
                        .write_all(&bytes)
                        .map_err(|error| Error::io("writing LowIR", &error))?,
                }
            }
            (EmitKind::Metadata | EmitKind::Link, Destination::Stdout) => {
                return Err(Error::usage(
                    "only --emit=llvm-ir can be written to standard output",
                ));
            }
        }
    }
    if command.json.as_ref().is_some_and(|json| json.artifacts) {
        let mut notices = String::new();
        for (emit, destination) in outputs {
            if let Destination::File(path) = destination {
                let _ = writeln!(
                    notices,
                    "{{\"$message_type\":\"artifact\",\"artifact\":{},\"emit\":\"{}\"}}",
                    json_string(&path.to_string_lossy()),
                    emit_name(*emit)
                );
            }
        }
        io::stderr()
            .lock()
            .write_all(notices.as_bytes())
            .map_err(|error| Error::io("writing artifact notifications", &error))?;
    }
    Ok(())
}
