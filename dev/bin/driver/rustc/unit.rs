//! Compile a Cargo unit, standalone program or probe. A library can
//! publish both an indexed image and a native object. A program or
//! `cdylib` links its dependencies' objects. The unit's expansion records
//! its own inputs for Cargo's dep-info.
use std::fmt::Write as _;
use std::hash::BuildHasher;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::Error;
use super::codegen::Panic;
use super::command::{Command, CrateType, EmitKind, Input, LintLevel};
use super::diagnostic::{Emitter, json_string};
use super::link::{self, Image, Natives};
use super::macro_host;
use super::query;
use super::recipe::{Closure, Dependency, Recipe, RecipeKind};
use super::session::{Plan, STDIN, Stdin, Unit};
use super::sysroot::Sysroot;
use crate::driver::source_graph::{Built, LintCap, Lints, Profile};
use crate::driver::{DepInfo, LintSetting, Reads, SourceFiles};
use crate::fasthash::HashSet;
use crate::syntax::configuration::Level;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Library,
    Cdylib,
    Program,
    ProcMacro,
}

fn unit_kind(command: &Command) -> Result<Kind, Error> {
    let types = command.crate_types();
    for kind in &types {
        match kind {
            CrateType::Dylib => return Err(Error::stage_b("--crate-type dylib")),
            CrateType::Staticlib => return Err(Error::stage_b("--crate-type staticlib")),
            CrateType::Bin | CrateType::Rlib | CrateType::Cdylib | CrateType::ProcMacro => {}
        }
    }
    match types.as_slice() {
        [CrateType::Rlib] => Ok(Kind::Library),
        [CrateType::Cdylib]
        | [CrateType::Cdylib, CrateType::Rlib]
        | [CrateType::Rlib, CrateType::Cdylib] => Ok(Kind::Cdylib),
        [CrateType::Bin] => Ok(Kind::Program),
        [CrateType::ProcMacro] => Ok(Kind::ProcMacro),
        _ => Err(Error::later("more than one --crate-type in one invocation")),
    }
}

/// Where one emitted file goes: a path, or standard output.
enum Destination {
    File(PathBuf),
    Image(PathBuf),
    Stdout,
}

impl Destination {
    fn path(&self) -> Option<&Path> {
        match self {
            Self::File(path) | Self::Image(path) => Some(path),
            Self::Stdout => None,
        }
    }
}

/// rustc's output names (`--emit KIND=PATH`, `-o`, `--out-dir`, the crate
/// name and `-C extra-filename`), in rustc's notification order.
fn outputs(
    command: &Command,
    kind: Kind,
    emitter: &Emitter,
) -> Result<Vec<(EmitKind, Destination)>, Error> {
    let emits = command.emits();
    let links: &[CrateType] = if kind == Kind::Program {
        &[CrateType::Bin]
    } else {
        &command.crate_types
    };
    let single = emits.len() == 1;
    if command.output.is_some() && !single {
        emitter.warning(
            "due to multiple output types requested, the explicitly specified output file name \
             will be adapted for each output type",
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
        if explicit
            .as_ref()
            .is_some_and(|path| path.as_os_str() == "-")
        {
            if *emit != EmitKind::LlvmIr {
                return Err(Error::usage(
                    "only --emit=llvm-ir can be written to standard output",
                ));
            }
            files.push((*emit, Destination::Stdout));
            continue;
        }
        let named = explicit
            .as_ref()
            .or(command.output.as_ref().filter(|_| single));
        if *emit == EmitKind::Link {
            for &link in links {
                let path = match named {
                    Some(path) => path.clone(),
                    None => folder.join(query::file_name(link, command)?),
                };
                let destination = match link {
                    CrateType::Bin | CrateType::Cdylib => Destination::Image(path),
                    _ => Destination::File(path),
                };
                files.push((*emit, destination));
            }
            continue;
        }
        let path = named.cloned().unwrap_or_else(|| {
            folder.join(match emit {
                EmitKind::DepInfo => format!("{stem}.d"),
                EmitKind::Metadata => format!("lib{stem}.rmeta"),
                EmitKind::LlvmIr => format!("{stem}.ll"),
                EmitKind::Link => unreachable!(),
            })
        });
        files.push((*emit, Destination::File(path)));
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

/// The variables the crate read that were set, once each in name order.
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
    let recipes = closure.libraries.iter().rev();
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
    // rustc looks a crate without a path up only when the crate is used.
    // The sysroot's are the session's own; any other is left out, so that
    // using it fails as an unknown crate.
    let externs = command
        .externs
        .iter()
        .filter_map(|(alias, path)| {
            let path = path.as_ref()?;
            Some(Dependency {
                alias: alias.clone(),
                path: std::path::absolute(path).unwrap_or_else(|_| path.clone()),
                generation: None,
            })
        })
        .collect();
    let cfgs = command
        .cfgs
        .iter()
        .map(|cfg| {
            cfg.to_str()
                .map(str::to_owned)
                .ok_or_else(|| Error::usage("a --cfg is not valid UTF-8"))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    // Cargo gives the same crate different unit hashes when features,
    // profiles or versions differ. Keep those units apart even when they
    // first meet in the graph of a much later consumer.
    let key = matches!(kind, Kind::Library | Kind::Cdylib).then(|| {
        let hash = crate::fasthash::Build.hash_one((
            &crate_name,
            &command.codegen.metadata,
            &command.codegen.extra_filename,
        ));
        format!("unit_{hash:016x}")
    });
    Ok(Recipe {
        key,
        image: None,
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
    let path = outputs
        .iter()
        .find_map(|(emit, destination)| match (emit, destination) {
            (EmitKind::DepInfo, Destination::File(path)) => Some(path.clone()),
            _ => None,
        })?;
    let targets: Vec<PathBuf> = [
        EmitKind::DepInfo,
        EmitKind::Link,
        EmitKind::LlvmIr,
        EmitKind::Metadata,
    ]
    .iter()
    .flat_map(|kind| {
        outputs
            .iter()
            .filter(move |(emit, _)| emit == kind)
            .filter_map(|(_, destination)| destination.path().map(Path::to_owned))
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

fn emit_name(emit: EmitKind) -> &'static str {
    match emit {
        EmitKind::DepInfo => "dep-info",
        EmitKind::Metadata => "metadata",
        EmitKind::LlvmIr => "llvm-ir",
        EmitKind::Link => "link",
    }
}

/// Compile one unit without a course mode.
pub(super) fn compile(
    command: &Command,
    files: &dyn SourceFiles,
    emitter: &Arc<Emitter>,
) -> Result<(), Error> {
    // `--test` builds the crate's harness program, whatever its crate type.
    let kind = if command.test {
        Kind::Program
    } else {
        unit_kind(command)?
    };
    if command.test && command.codegen.panic == Panic::Abort {
        return Err(Error::usage(
            "building tests with panic=abort is not supported without `-Zpanic_abort_tests`",
        ));
    }
    let proc_macro_unit = kind == Kind::ProcMacro
        || command.test
            && command
                .externs
                .iter()
                .any(|(name, path)| name == "proc_macro" && path.is_none());
    if command.codegen.prefer_dynamic && !proc_macro_unit {
        return Err(Error::stage_b("-C prefer-dynamic"));
    }
    let outputs = outputs(command, kind, emitter)?;
    let linked = outputs.iter().any(|(emit, _)| *emit == EmitKind::Link);
    if linked
        && matches!(kind, Kind::Program | Kind::Cdylib)
        && outputs.iter().any(|(emit, _)| *emit == EmitKind::LlvmIr)
    {
        return Err(Error::later(
            "--emit=llvm-ir together with a linked native image",
        ));
    }
    let (root, stdin) = root(command)?;
    let mut recipe = describe(command, kind, root)?;
    let closure = Closure::new(&mut recipe.externs, linked && kind != Kind::Library)?;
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
            test_harness: command.test,
        },
        dep_info: dep_info(command, &outputs),
        warnings: emitter.clone(),
    };
    let link_output = outputs
        .iter()
        .find_map(|(emit, destination)| match destination {
            Destination::Image(path) => Some(path),
            Destination::File(path) if *emit == EmitKind::Link && kind == Kind::ProcMacro => {
                Some(path)
            }
            _ => None,
        });
    let image = |output| Image {
        output,
        shared: kind == Kind::Cdylib,
        level: command.codegen.object_level(),
        codegen_units: command.codegen.codegen_units(),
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
    let (built, host) = match (kind, link_output) {
        (Kind::ProcMacro, Some(output)) => {
            let (host, built) =
                macro_host::build(command, files, &sysroot, &closure, unit, image(output))?;
            (built, Some(host))
        }
        (Kind::Program | Kind::Cdylib, Some(output)) => {
            let (invocation, _) = Plan {
                hosted: sysroot.hosted(command.codegen.panic, command.test)?,
                closure: &closure,
                unit,
                added: Vec::new(),
                library: kind == Kind::Cdylib,
                arguments: Vec::new(),
            }
            .invocation(command.codegen.object_level())?;
            (
                link::program(&invocation, files, &sysroot, image(output))?,
                None,
            )
        }
        _ => {
            let archive = outputs.iter().find_map(|(emit, destination)| {
                (*emit == EmitKind::Link && kind == Kind::Library)
                    .then(|| destination.path())
                    .flatten()
            });
            (
                check(command, files, &sysroot, &closure, unit, kind, archive)?,
                None,
            )
        }
    };
    recipe.environment = read_environment(built.reads.as_ref());
    recipe.host = host;
    write_outputs(command, &outputs, &recipe, &built)
}

/// Only the unit itself expands, checks and lowers. An archive needs a
/// native object as well. Keep the text view only for `--emit=llvm-ir`.
fn check(
    command: &Command,
    files: &dyn SourceFiles,
    sysroot: &Sysroot,
    closure: &Closure,
    unit: Unit<'_>,
    kind: Kind,
    archive: Option<&Path>,
) -> Result<Built, Error> {
    let (mut invocation, _) = Plan {
        hosted: sysroot.hosted(command.codegen.panic, command.test)?,
        closure,
        unit,
        added: Vec::new(),
        library: kind != Kind::Program,
        arguments: Vec::new(),
    }
    .invocation(command.codegen.object_level())?;
    invocation.source_graph.libraries.lowir = command
        .emits()
        .iter()
        .any(|(emit, _)| *emit == EmitKind::LlvmIr);
    if let Some(path) = archive {
        let object = link::with_suffix(path, ".rustgm.o");
        let (built, object_paths) = link::object(
            &invocation,
            files,
            sysroot,
            command.codegen.object_level(),
            command.codegen.codegen_units(),
            &object,
            None,
        )?;
        for path in object_paths {
            let _ = std::fs::remove_file(path);
        }
        return Ok(built);
    }
    invocation.source_options.inspection.metadata_only = !invocation.source_graph.libraries.lowir;
    invocation
        .compile_source_graph(files, |_, _| Ok(()))
        .map_err(Error::Compile)
}

fn write_outputs(
    command: &Command,
    outputs: &[(EmitKind, Destination)],
    recipe: &Recipe,
    built: &Built,
) -> Result<(), Error> {
    let text = recipe.render()?;
    let published = built
        .library
        .as_ref()
        .map(|library| (library, library.generation(&text)));
    for (index, (emit, destination)) in outputs.iter().enumerate() {
        match (emit, destination) {
            // Expansion wrote the dep-info and the linker wrote the image.
            (EmitKind::DepInfo, _) | (_, Destination::Image(_)) => {}
            (EmitKind::Metadata | EmitKind::Link, Destination::File(path)) => {
                // With a single `-o` or `--emit=link=PATH` and two crate
                // types, rustc names both artifacts alike. The last wins.
                let shadowed = outputs[index + 1..]
                    .iter()
                    .any(|(_, next)| matches!(next, Destination::Image(image) if image == path));
                if shadowed {
                    continue;
                }
                if let Some((library, generation)) = published {
                    library
                        .write(path, &text, generation, *emit == EmitKind::Link)
                        .map_err(|error| {
                            Error::io(format_args!("writing {}", path.display()), &error)
                        })?;
                } else {
                    write_atomically(path, text.as_bytes())?;
                }
            }
            (EmitKind::LlvmIr, destination) => {
                let bytes = built
                    .lowir
                    .as_deref()
                    .ok_or_else(|| Error::usage("the session produced no LowIR for the crate"))?;
                match destination {
                    Destination::File(path) => write_atomically(path, bytes)?,
                    Destination::Image(_) => unreachable!(),
                    Destination::Stdout => io::stdout()
                        .lock()
                        .write_all(bytes)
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
            if let Some(path) = destination.path() {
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
