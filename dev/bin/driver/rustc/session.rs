//! One source-graph session in the driver's own course options: the hosted
//! std graph (the sysroot's `hosted-*.args`), a crate's recipe closure in
//! dependency order, the crate itself, and for a macro host the crates that
//! follow it. Every library of the closure is keyed apart from std's graph
//! and from the others and gets exactly its own externs, environment and
//! macro hosts, as its own unit gave them.
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::Error;
use super::recipe::{self, Closure, Recipe, utf8};
use super::sysroot::Hosted;
use crate::driver::source_graph::{Profile, WarningSink};
use crate::driver::{Arguments, DepInfo, Invocation, SourceFiles};
use crate::fasthash::HashSet;

/// rustc's name for standard input in diagnostics.
pub(super) const STDIN: &str = "<anon>";

/// The unit's own crate and what its unit asks of it.
pub(super) struct Unit<'a> {
    pub(super) recipe: &'a Recipe,
    pub(super) profile: Profile,
    pub(super) dep_info: Option<DepInfo>,
    // Where the crate's warnings go, in rustc's diagnostic formats.
    pub(super) warnings: Arc<dyn WarningSink + Send + Sync>,
}

/// A crate the session compiles after the unit's own, which reaches every
/// earlier crate by key, such as a macro host's generated harness.
pub(super) struct Added {
    pub(super) key: &'static str,
    pub(super) root: PathBuf,
}

pub(super) struct Plan<'a> {
    pub(super) hosted: Hosted,
    pub(super) closure: &'a Closure,
    pub(super) unit: Unit<'a>,
    pub(super) added: Vec<Added>,
    // The final crate is a library rather than the program.
    pub(super) library: bool,
    // Session options beyond the guests', such as `--proc-macro-crate`.
    pub(super) arguments: Vec<OsString>,
}

/// Session keys: a crate's name, unless the sysroot or another crate of the
/// session holds it; then the name and the unit's `-C extra-filename`.
fn keys(reserved: &HashSet<String>, recipes: &[&Recipe]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::with_capacity(recipes.len());
    for recipe in recipes {
        if let Some(key) = &recipe.key {
            keys.push(key.clone());
            continue;
        }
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
fn hosted_keys(hosted: &[OsString], added: &[Added]) -> HashSet<String> {
    let mut reserved = HashSet::default();
    reserved.insert("core".to_owned());
    reserved.extend(added.iter().map(|added| added.key.to_owned()));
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

fn add(arguments: &mut Vec<OsString>, option: &str, value: String) {
    arguments.push(option.into());
    arguments.push(value.into());
}

/// The course options for one guest, as `build_self_hosting.source_arguments`
/// writes them, with the macro crates it uses.
fn guest_arguments(
    key: &str,
    recipe: &Recipe,
    externs: &[(String, String)],
    here: Option<&Path>,
    arguments: &mut Vec<OsString>,
) -> Result<(), Error> {
    // A relative root stays as given while the session runs in its folder,
    // as every unit of one Cargo build does.
    let root = if recipe.root.is_relative() && here != Some(recipe.directory.as_path()) {
        recipe.directory.join(&recipe.root)
    } else {
        recipe.root.clone()
    };
    add(
        arguments,
        "--source-guest",
        format!(
            "{key}@{}={}",
            recipe::edition_name(recipe.edition),
            utf8(&root)?
        ),
    );
    add(arguments, "--source-guest-cfg", key.into());
    for cfg in &recipe.cfgs {
        add(arguments, "--source-guest-cfg", format!("{key}={cfg}"));
    }
    for (name, value) in &recipe.environment {
        add(
            arguments,
            "--source-guest-env",
            format!("{key}={name}={value}"),
        );
    }
    if key != recipe.crate_name {
        add(
            arguments,
            "--source-guest-crate-name",
            format!("{key}={}", recipe.crate_name),
        );
    }
    add(arguments, "--source-guest-extern", key.into());
    for (alias, target) in externs {
        add(
            arguments,
            "--source-guest-extern",
            format!("{key}={alias}={target}"),
        );
    }
    if recipe.stable {
        add(arguments, "--source-guest-stable", key.into());
    }
    Ok(())
}

impl Plan<'_> {
    /// The session's invocation and the unit crate's key.
    pub(super) fn invocation(self, level: u32) -> Result<(Invocation, String), Error> {
        let reserved = hosted_keys(&self.hosted.arguments, &self.added);
        let recipes: Vec<&Recipe> = self
            .closure
            .libraries
            .iter()
            .chain([self.unit.recipe])
            .collect();
        let keys = keys(&reserved, &recipes);
        let here = std::env::current_dir().and_then(std::fs::canonicalize).ok();
        let mut generated = Vec::new();
        for (index, recipe) in recipes.iter().enumerate() {
            let key = &keys[index];
            let mut externs = Vec::new();
            let mut seen = HashSet::default();
            for dependency in &recipe.externs {
                let alias = &dependency.alias;
                let (position, imported) = self.closure.resolve(&dependency.path)?;
                // Cargo may pass the package library again as a dev-dependency.
                // Keep different aliases and let conflicting providers reach
                // the usual duplicate-name check.
                if !seen.insert((alias, position)) {
                    continue;
                }
                if let Some(host) = &imported.host {
                    add(
                        &mut generated,
                        "--source-guest-proc-macro-extern",
                        format!("{key}={alias}={}", utf8(&host.interface)?),
                    );
                    add(
                        &mut generated,
                        "--source-guest-proc-macro-host",
                        format!("{key}={alias}={}", utf8(&host.executable)?),
                    );
                    continue;
                }
                let target = imported
                    .key
                    .as_ref()
                    .ok_or_else(|| Error::usage("missing imported crate identity"))?;
                externs.push((alias.clone(), target.clone()));
            }
            guest_arguments(key, recipe, &externs, here.as_deref(), &mut generated)?;
        }
        for added in &self.added {
            add(
                &mut generated,
                "--source-guest",
                format!("{}@2024={}", added.key, utf8(&added.root)?),
            );
            add(&mut generated, "--source-guest-cfg", added.key.into());
        }
        let mut arguments = Arguments::default();
        arguments
            .read(
                self.hosted
                    .arguments
                    .into_iter()
                    .chain(generated)
                    .chain(self.arguments),
            )
            .map_err(Error::Compile)?;
        arguments.source_graph.libraries = self.hosted.libraries;
        for (index, dependency) in self.closure.libraries.iter().enumerate() {
            if let Some(image) = &dependency.image {
                arguments
                    .source_graph
                    .libraries
                    .imports
                    .insert(keys[index].clone(), image.clone());
            }
            arguments.source_graph.set_profile(
                &keys[index],
                Profile {
                    debug_assertions: dependency.debug_assertions,
                    overflow_checks: Some(dependency.overflow_checks),
                    proc_macro: false,
                    lints: None,
                    closed_environment: true,
                    test_harness: false,
                },
            );
        }
        let key = keys[recipes.len() - 1].clone();
        arguments.source_graph.set_profile(&key, self.unit.profile);
        arguments.source_graph.set_reads(&key);
        arguments.source_graph.set_warnings(self.unit.warnings);
        if let Some(dep_info) = self.unit.dep_info {
            arguments.source_graph.set_dep_info(&key, dep_info);
        }
        if self.library {
            arguments.source_graph.set_final_library();
            if self.unit.recipe.key.is_some() {
                arguments.source_graph.libraries.export = crate::driver::library::Export::Crate;
            }
        }
        let mut invocation = Invocation::configure(arguments).map_err(Error::Compile)?;
        // rustc's sysroot is built without overflow checks; every unit's
        // crate takes its own setting from its profile.
        invocation.source_options.arithmetic = crate::names::Arithmetic::Wrapping;
        // With no optimizer the caller cannot benefit from another copy
        // of a concrete #[inline] body. Keep exporting it to future clients.
        if level == 0 {
            invocation.source_options.bodies.inline_calls = crate::names::InlineCalls::PreferNative;
        }
        Ok((invocation, key))
    }
}

/// Standard input as the crate's root, under rustc's name for it.
pub(super) struct Stdin<'a> {
    pub(super) files: &'a dyn SourceFiles,
    pub(super) bytes: Vec<u8>,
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
