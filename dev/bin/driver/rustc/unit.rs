//! Library units, program checks and build-script probes.
//!
//! Each is one in-process source-graph session over the hosted std graph
//! (the sysroot's `hosted-*.args`), the crate's recipe closure in
//! dependency order and the crate itself. The session expands, checks and
//! lowers every crate and writes nothing but the crate's dep-info; this
//! interface then writes the crate's recipe at each library output name.
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::Error;
use super::command::{Command, CrateType, EmitKind, Input, LintLevel};
use super::query;
use super::recipe::{self, Recipe, utf8};
use super::sysroot::Sysroot;
use crate::driver::source_graph::{Lints, Profile};
use crate::driver::{Arguments, DepInfo, Invocation, LintSetting, SourceFiles};
use crate::fasthash::HashSet;
use crate::names;
use crate::syntax::configuration::Level;

/// rustc's name for standard input in diagnostics.
const STDIN: &str = "<anon>";
/// The crates every guest reaches by name, as rustc's sysroot provides them.
const SYSROOT_CRATES: &[&str] = &["core", "alloc", "std", "proc_macro"];
/// Variables of Cargo's environment that are its own, not the crate's.
const CARGO_ONLY: &[&str] = &["CARGO_MAKEFLAGS", "CARGO_ENCODED_RUSTFLAGS"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Library,
    // A program checked without linking, as `cargo check` asks.
    Program,
}

fn unit_kind(command: &Command) -> Result<Kind, Error> {
    let types = command.crate_types();
    for kind in &types {
        match kind {
            CrateType::Dylib => return Err(Error::stage_b("--crate-type dylib")),
            CrateType::Cdylib => return Err(Error::stage_b("--crate-type cdylib")),
            CrateType::Staticlib => return Err(Error::stage_b("--crate-type staticlib")),
            CrateType::ProcMacro => return Err(Error::later("--crate-type proc-macro")),
            CrateType::Bin | CrateType::Rlib => {}
        }
    }
    match types.as_slice() {
        [CrateType::Rlib] => Ok(Kind::Library),
        [CrateType::Bin] => Ok(Kind::Program),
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
    if kind == Kind::Program && emits.iter().any(|(emit, _)| *emit == EmitKind::Link) {
        return Err(Error::later(
            "linking a program (--crate-type bin --emit=link)",
        ));
    }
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
                EmitKind::Link => query::file_name(CrateType::Rlib, command)?,
            })),
        };
        files.push((*emit, destination));
    }
    Ok(files)
}

/// The variables the crate may read with `env!` and `option_env!` that
/// belong to its unit: Cargo's, `OUT_DIR`, and the `rustc-env` variables its
/// build script set. A later session compiles the crate with these values.
fn crate_environment() -> Vec<(String, String)> {
    let mut script = HashSet::default();
    if let Some(out_dir) = std::env::var_os("OUT_DIR") {
        // Cargo keeps a build script's directives beside its OUT_DIR.
        let output = Path::new(&out_dir).with_file_name("output");
        if let Ok(text) = std::fs::read_to_string(output) {
            for line in text.lines() {
                let directive = line
                    .strip_prefix("cargo::rustc-env=")
                    .or_else(|| line.strip_prefix("cargo:rustc-env="));
                if let Some((name, _)) = directive.and_then(|rest| rest.split_once('=')) {
                    script.insert(name.to_owned());
                }
            }
        }
    }
    let mut variables: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, _)| {
            (name == "CARGO"
                || name.starts_with("CARGO_")
                || name == "OUT_DIR"
                || script.contains(name))
                && !CARGO_ONLY.contains(&name.as_str())
        })
        .collect();
    variables.sort_unstable();
    variables
}

fn lint_settings(command: &Command) -> Result<Lints, Error> {
    let capped = match command.cap_lints {
        None | Some(LintLevel::Deny | LintLevel::Forbid) => false,
        Some(LintLevel::Allow) => true,
        Some(LintLevel::Warn | LintLevel::ForceWarn) => {
            return Err(Error::later("--cap-lints warn"));
        }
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
    Ok(Lints {
        capped,
        levels: levels.into_boxed_slice(),
    })
}

/// Session keys: a crate's name, unless the sysroot or another crate of the
/// session holds it; then the name and the unit's `-C extra-filename`.
fn keys(reserved: &HashSet<String>, recipes: &[&Recipe]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::with_capacity(recipes.len());
    for recipe in recipes {
        let shared = recipes
            .iter()
            .filter(|other| other.crate_name == recipe.crate_name)
            .count()
            > 1;
        let mut key = if shared || reserved.contains(&recipe.crate_name) {
            let suffix: String = recipe
                .unit
                .strip_prefix(recipe.crate_name.as_str())
                .unwrap_or_default()
                .trim_start_matches('-')
                .chars()
                .map(|letter| {
                    if letter.is_ascii_alphanumeric() {
                        letter
                    } else {
                        '_'
                    }
                })
                .collect();
            let suffix = if suffix.is_empty() {
                "unit".into()
            } else {
                suffix
            };
            format!("{}_{suffix}", recipe.crate_name)
        } else {
            recipe.crate_name.clone()
        };
        while reserved.contains(&key) || keys.contains(&key) {
            key.push('_');
        }
        keys.push(key);
    }
    keys
}

/// The hosted guests' keys: the names after each `--source-guest`.
fn hosted_keys(hosted: &[OsString]) -> HashSet<String> {
    let mut reserved = HashSet::default();
    reserved.insert("core".to_owned());
    for pair in hosted.windows(2) {
        if pair[0] == "--source-guest"
            && let Some(name) = pair[1]
                .to_str()
                .and_then(|value| value.split(['@', '=']).next())
        {
            reserved.insert(name.to_owned());
        }
    }
    reserved
}

/// The course options for one guest, as `build_self_hosting.source_arguments`
/// writes them.
fn guest_arguments(
    key: &str,
    recipe: &Recipe,
    externs: &[(String, String)],
    arguments: &mut Vec<OsString>,
) -> Result<(), Error> {
    let mut add = |option: &str, value: String| {
        arguments.push(option.into());
        arguments.push(value.into());
    };
    add(
        "--source-guest",
        format!(
            "{key}@{}={}",
            recipe::edition_name(recipe.edition),
            utf8(&recipe.root)?
        ),
    );
    add("--source-guest-cfg", key.into());
    for cfg in &recipe.cfgs {
        add("--source-guest-cfg", format!("{key}={cfg}"));
    }
    for (name, value) in &recipe.environment {
        add("--source-guest-env", format!("{key}={name}={value}"));
    }
    if key != recipe.crate_name {
        add(
            "--source-guest-crate-name",
            format!("{key}={}", recipe.crate_name),
        );
    }
    add("--source-guest-extern", key.into());
    for (alias, target) in externs {
        add("--source-guest-extern", format!("{key}={alias}={target}"));
    }
    if recipe.stable {
        add("--source-guest-stable", key.into());
    }
    Ok(())
}

/// One check session: the hosted graph, the recipe closure and the crate.
fn session(
    hosted: Vec<OsString>,
    closure: &[(PathBuf, Recipe)],
    recipe: &Recipe,
    profile: Profile,
    dep_info: Option<DepInfo>,
    library: bool,
) -> Result<Invocation, Error> {
    let reserved = hosted_keys(&hosted);
    let recipes: Vec<&Recipe> = closure
        .iter()
        .map(|(_, recipe)| recipe)
        .chain([recipe])
        .collect();
    let keys = keys(&reserved, &recipes);
    let key_of = |path: &Path| -> Result<String, Error> {
        let canonical = std::fs::canonicalize(path)
            .map_err(|error| Error::io(format_args!("{}", path.display()), &error))?;
        closure
            .iter()
            .position(|(seen, _)| *seen == canonical)
            .map(|index| keys[index].clone())
            .ok_or_else(|| Error::usage(format!("{} is not in the session", path.display())))
    };
    let mut generated = Vec::new();
    for (index, recipe) in recipes.iter().enumerate() {
        let externs = recipe
            .externs
            .iter()
            .map(|(alias, path)| Ok((alias.clone(), key_of(path)?)))
            .collect::<Result<Vec<_>, Error>>()?;
        guest_arguments(&keys[index], recipe, &externs, &mut generated)?;
    }
    let mut arguments = Arguments::default();
    arguments
        .read(hosted.into_iter().chain(generated))
        .map_err(Error::Compile)?;
    for (index, dependency) in closure.iter().map(|(_, recipe)| recipe).enumerate() {
        arguments.source_graph.set_profile(
            &keys[index],
            Profile {
                debug_assertions: dependency.debug_assertions,
                lints: None,
            },
        );
    }
    let key = &keys[recipes.len() - 1];
    arguments.source_graph.set_profile(key, profile);
    if let Some(dep_info) = dep_info {
        arguments.source_graph.set_dep_info(key, dep_info);
    }
    if library {
        arguments.source_graph.set_final_library();
    }
    Invocation::configure(arguments).map_err(Error::Compile)
}

/// Standard input as the crate's root, under rustc's name for it.
struct Stdin<'a> {
    files: &'a dyn SourceFiles,
    bytes: Vec<u8>,
}

impl SourceFiles for Stdin<'_> {
    fn open_backend(&self) -> io::Result<Box<dyn crate::backend::Backend>> {
        self.files.open_backend()
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        if path == Path::new(STDIN) {
            return Ok(path.to_owned());
        }
        self.files.canonicalize(path)
    }

    fn is_file(&self, canonical: &Path) -> io::Result<bool> {
        if canonical == Path::new(STDIN) {
            return Ok(true);
        }
        self.files.is_file(canonical)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if path == Path::new(STDIN) {
            return Ok(self.bytes.clone());
        }
        self.files.read(path)
    }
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
    if command.codegen.prefer_dynamic {
        return Err(Error::stage_b("-C prefer-dynamic"));
    }
    let outputs = outputs(command, kind)?;
    let crate_name = command.crate_name()?;
    let stable = !query::bootstrap(Some(&crate_name));
    let (root, stdin) = match &command.input {
        Some(Input::File(path)) => {
            let root = std::path::absolute(path).and_then(|root| {
                std::fs::metadata(&root)?;
                Ok(root)
            });
            let root = root.map_err(|error| {
                Error::usage(format!("couldn't read `{}`: {error}", path.display()))
            })?;
            (root, None)
        }
        Some(Input::Stdin) => {
            let mut bytes = Vec::new();
            io::stdin()
                .lock()
                .read_to_end(&mut bytes)
                .map_err(|error| Error::io("reading standard input", &error))?;
            (PathBuf::from(STDIN), Some(bytes))
        }
        None => return Err(Error::usage("no input filename given")),
    };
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
    let closure = recipe::closure(&externs)?;
    let cfgs = command
        .cfgs
        .iter()
        .map(|cfg| {
            cfg.to_str()
                .map(str::to_owned)
                .ok_or_else(|| Error::usage("a --cfg is not valid UTF-8"))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let recipe = Recipe {
        unit: format!("{crate_name}{}", command.codegen.extra_filename),
        crate_name,
        edition: command.edition(),
        root,
        stable,
        debug_assertions: command.codegen.debug_assertions(),
        cfgs,
        environment: crate_environment(),
        externs,
        search: command.search.clone(),
        libraries: command.libraries.clone(),
    };
    // The crate's own cfg table must parse before the session starts.
    query::configuration(command)?;
    let targets: Vec<PathBuf> = {
        let mut targets: Vec<PathBuf> = outputs
            .iter()
            .filter_map(|(_, destination)| match destination {
                Destination::File(path) => Some(path.clone()),
                Destination::Stdout => None,
            })
            .collect();
        targets.sort();
        targets
    };
    // rustc names the files of a crate given by a relative path relative
    // to the working directory, as Cargo gives its workspace members.
    let relative_to = match &command.input {
        Some(Input::File(path)) if path.is_relative() => {
            std::env::current_dir().and_then(std::fs::canonicalize).ok()
        }
        _ => None,
    };
    let dep_info = outputs
        .iter()
        .find_map(|(emit, destination)| match (emit, destination) {
            (EmitKind::DepInfo, Destination::File(path)) => Some(DepInfo {
                path: path.clone(),
                targets: targets.clone(),
                relative_to: relative_to.clone(),
            }),
            _ => None,
        });
    let hosted = Sysroot::find(command.sysroot.as_deref())?.hosted(command.codegen.panic)?;
    let profile = Profile {
        debug_assertions: recipe.debug_assertions,
        lints: Some(lint_settings(command)?),
    };
    let invocation = session(
        hosted,
        &closure,
        &recipe,
        profile,
        dep_info,
        kind == Kind::Library,
    )?;
    let program = match stdin {
        Some(bytes) => invocation.check_source_graph(&Stdin { files, bytes }),
        None => invocation.check_source_graph(files),
    }
    .map_err(Error::Compile)?;
    write_outputs(command, &outputs, &recipe, program)
}

fn write_outputs(
    command: &Command,
    outputs: &[(EmitKind, Destination)],
    recipe: &Recipe,
    program: Option<(names::Program, names::LibraryIdentity)>,
) -> Result<(), Error> {
    let text = recipe.render()?;
    let mut program = program;
    for (emit, destination) in outputs {
        match (emit, destination) {
            // The session wrote the dep-info as the crate's expansion read it.
            (EmitKind::DepInfo, _) => {}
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
