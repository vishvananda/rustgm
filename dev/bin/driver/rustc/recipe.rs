//! A recipe records a unit's identity, options, externs and native links.
//! A Rust library embeds it in the directory of its compiled image. A
//! procedural macro leaves just the recipe naming its interface and host.
//! Values are escaped so each field occupies one line.
use std::path::{Path, PathBuf};

use super::Error;
use crate::edition::Edition;

const FORMAT: &str = "rustgm-recipe/2";

/// A procedural-macro crate's built host: the interface the expander reads
/// and the executable that serves it.
pub(super) struct MacroHost {
    pub(super) interface: PathBuf,
    pub(super) executable: PathBuf,
}

/// What a recipe stands for: a library, or a procedural-macro crate that
/// dependents load through its host.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RecipeKind {
    Library,
    ProcMacro,
}

pub(super) struct Recipe {
    // A compiled library keeps the same identity in every dependent's graph.
    pub(super) key: Option<String>,
    pub(super) image: Option<PathBuf>,
    pub(super) kind: RecipeKind,
    pub(super) crate_name: String,
    // The crate name and `-C extra-filename`: Cargo's unit identity.
    pub(super) unit: String,
    pub(super) edition: Edition,
    // The root as the unit's command line gave it, and the folder a
    // relative root is in: `file!()` and panic locations name the root as
    // given, as rustc's do.
    pub(super) root: PathBuf,
    pub(super) directory: PathBuf,
    // Whether `#![feature]` is E0554, as on the stable channel.
    pub(super) stable: bool,
    pub(super) debug_assertions: bool,
    pub(super) overflow_checks: bool,
    pub(super) cfgs: Vec<String>,
    // The variables the crate's expansion read that were set, in name
    // order. A later session sees exactly these.
    pub(super) environment: Vec<(String, String)>,
    // `--extern ALIAS=PATH`, each path a dependency's recipe.
    pub(super) externs: Vec<(String, PathBuf)>,
    // `-L` and `-l` as written, for the program that links the crate.
    pub(super) search: Vec<String>,
    pub(super) libraries: Vec<String>,
    // Present exactly for a procedural-macro crate's `.so`.
    pub(super) host: Option<MacroHost>,
}

pub(super) fn edition_name(edition: Edition) -> &'static str {
    match edition {
        Edition::E2015 => "2015",
        Edition::E2018 => "2018",
        Edition::E2021 => "2021",
        Edition::E2024 => "2024",
    }
}

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn unescape(value: &str) -> Option<String> {
    let mut text = String::with_capacity(value.len());
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            text.push(character);
            continue;
        }
        text.push(match characters.next()? {
            '\\' => '\\',
            'n' => '\n',
            'r' => '\r',
            _ => return None,
        });
    }
    Some(text)
}

pub(super) fn utf8(path: &Path) -> Result<&str, Error> {
    path.to_str()
        .ok_or_else(|| Error::usage(format!("{} is not a UTF-8 path", path.display())))
}

fn switch(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

impl Recipe {
    pub(super) fn render(&self) -> Result<String, Error> {
        let mut lines = vec![FORMAT.to_owned()];
        let mut add = |key: &str, value: &str| lines.push(format!("{key} {}", escape(value)));
        add("crate-name", &self.crate_name);
        add("unit", &self.unit);
        if let Some(key) = &self.key {
            add("key", key);
        }
        add(
            "kind",
            match self.kind {
                RecipeKind::Library => "lib",
                RecipeKind::ProcMacro => "proc-macro",
            },
        );
        add("edition", edition_name(self.edition));
        add("root", utf8(&self.root)?);
        add("directory", utf8(&self.directory)?);
        add("channel", if self.stable { "stable" } else { "nightly" });
        add("debug-assertions", switch(self.debug_assertions));
        add("overflow-checks", switch(self.overflow_checks));
        for cfg in &self.cfgs {
            add("cfg", cfg);
        }
        for (name, value) in &self.environment {
            add("env", &format!("{name}={value}"));
        }
        for (alias, path) in &self.externs {
            add("extern", &format!("{alias}={}", utf8(path)?));
        }
        for search in &self.search {
            add("link-search", search);
        }
        for library in &self.libraries {
            add("link-lib", library);
        }
        if let Some(host) = &self.host {
            add("macro-interface", utf8(&host.interface)?);
            add("macro-host", utf8(&host.executable)?);
        }
        Ok(super::query::lines_text(&lines))
    }

    pub(super) fn load(path: &Path, link: bool) -> Result<Self, Error> {
        let invalid = |reason: &str| {
            Error::usage(format!(
                "{} is not a RustGM library recipe: {reason}",
                path.display()
            ))
        };
        let (text, image) = crate::driver::library::recipe(path, link).map_err(|error| {
            Error::usage(format!(
                "cannot read the library at {}: {error}",
                path.display()
            ))
        })?;
        let mut lines = text.lines();
        if lines.next() != Some(FORMAT) {
            return Err(invalid(
                "expected a recipe; was it written by another compiler?",
            ));
        }
        let mut recipe = Self {
            key: None,
            image,
            kind: RecipeKind::Library,
            crate_name: String::new(),
            unit: String::new(),
            edition: Edition::E2015,
            root: PathBuf::new(),
            directory: PathBuf::new(),
            stable: true,
            debug_assertions: false,
            overflow_checks: false,
            cfgs: Vec::new(),
            environment: Vec::new(),
            externs: Vec::new(),
            search: Vec::new(),
            libraries: Vec::new(),
            host: None,
        };
        let (mut interface, mut executable) = (None, None);
        for line in lines {
            let (key, value) = line.split_once(' ').ok_or_else(|| invalid(line))?;
            let value = unescape(value).ok_or_else(|| invalid(line))?;
            match key {
                "crate-name" => recipe.crate_name = value,
                "unit" => recipe.unit = value,
                "key" => recipe.key = Some(value),
                "kind" => {
                    recipe.kind = match value.as_str() {
                        "lib" => RecipeKind::Library,
                        "proc-macro" => RecipeKind::ProcMacro,
                        _ => return Err(invalid(line)),
                    };
                }
                "edition" => {
                    recipe.edition =
                        Edition::parse(value.as_bytes()).ok_or_else(|| invalid(line))?;
                }
                "root" => recipe.root = value.into(),
                "directory" => recipe.directory = value.into(),
                "channel" => recipe.stable = value == "stable",
                "debug-assertions" => recipe.debug_assertions = value == "on",
                "overflow-checks" => recipe.overflow_checks = value == "on",
                "cfg" => recipe.cfgs.push(value),
                "env" => {
                    let (name, value) = value.split_once('=').ok_or_else(|| invalid(line))?;
                    recipe.environment.push((name.into(), value.into()));
                }
                "extern" => {
                    let (alias, path) = value.split_once('=').ok_or_else(|| invalid(line))?;
                    recipe.externs.push((alias.into(), path.into()));
                }
                "link-search" => recipe.search.push(value),
                "link-lib" => recipe.libraries.push(value),
                "macro-interface" => interface = Some(PathBuf::from(value)),
                "macro-host" => executable = Some(PathBuf::from(value)),
                _ => return Err(invalid(line)),
            }
        }
        if recipe.crate_name.is_empty()
            || recipe.unit.is_empty()
            || recipe.root.as_os_str().is_empty()
        {
            return Err(invalid("a crate name, unit and root are required"));
        }
        if recipe.image.is_some() && recipe.key.is_none() {
            return Err(invalid("missing compiled unit identity"));
        }
        recipe.host = match (interface, executable) {
            (Some(interface), Some(executable)) => Some(MacroHost {
                interface,
                executable,
            }),
            (None, None) => None,
            _ => return Err(invalid("a macro host needs its interface and executable")),
        };
        Ok(recipe)
    }
}

/// The recipes a crate's externs reach: the libraries a session compiles
/// again, each after its dependencies and once, and the macro crates whose
/// hosts expand their users. A macro crate's own dependencies belong to its
/// host, so the walk stops there. Both are keyed by [`identity`].
#[derive(Default)]
pub(super) struct Closure {
    pub(super) libraries: Vec<(PathBuf, Recipe)>,
    pub(super) macros: Vec<(PathBuf, Recipe)>,
}

impl Closure {
    pub(super) fn new(externs: &[(String, PathBuf)], link: bool) -> Result<Self, Error> {
        let mut closure = Self::default();
        for (_, path) in externs {
            closure.visit(path, &mut Vec::new(), link)?;
        }
        Ok(closure)
    }

    fn visit(&mut self, path: &Path, active: &mut Vec<PathBuf>, link: bool) -> Result<(), Error> {
        let canonical = canonical(path)?;
        let identity = unit_identity(&canonical);
        if self
            .libraries
            .iter()
            .chain(&self.macros)
            .any(|(seen, _)| *seen == identity)
        {
            return Ok(());
        }
        if active.contains(&identity) {
            return Err(Error::usage(format!(
                "the library recipes at {} depend on each other",
                path.display()
            )));
        }
        let recipe = Recipe::load(&canonical, link)?;
        if recipe.kind == RecipeKind::ProcMacro {
            if recipe.host.is_none() {
                return Err(Error::usage(format!(
                    "{} is a procedural-macro crate's metadata, not its built host",
                    path.display()
                )));
            }
            self.macros.push((identity, recipe));
            return Ok(());
        }
        active.push(identity.clone());
        for (_, dependency) in &recipe.externs {
            self.visit(dependency, active, link)?;
        }
        active.pop();
        self.libraries.push((identity, recipe));
        Ok(())
    }

    /// The macro crate at `path`, if it is one of this closure's.
    pub(super) fn macro_host(&self, path: &Path) -> Result<Option<&MacroHost>, Error> {
        let identity = identity(path)?;
        Ok(self
            .macros
            .iter()
            .find(|(seen, _)| *seen == identity)
            .and_then(|(_, recipe)| recipe.host.as_ref()))
    }
}

/// The unit a library file belongs to: its canonical path without `.rlib`
/// or `.rmeta`. Cargo hands one dependent a unit's metadata and another its
/// archive, and both hold the same recipe, so a diamond reaches one crate.
pub(super) fn identity(path: &Path) -> Result<PathBuf, Error> {
    canonical(path).map(|canonical| unit_identity(&canonical))
}

fn unit_identity(canonical: &Path) -> PathBuf {
    match canonical.extension().and_then(std::ffi::OsStr::to_str) {
        Some("rlib" | "rmeta") => canonical.with_extension(""),
        _ => canonical.to_path_buf(),
    }
}

pub(super) fn canonical(path: &Path) -> Result<PathBuf, Error> {
    std::fs::canonicalize(path).map_err(|error| {
        Error::usage(format!(
            "cannot find the library at {}: {error}",
            path.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::{Edition, Recipe, RecipeKind, escape, unescape};

    #[test]
    fn recipes_keep_multiline_values_on_one_line() -> Result<(), String> {
        let recipe = Recipe {
            key: None,
            image: None,
            kind: RecipeKind::Library,
            crate_name: "alpha".into(),
            unit: "alpha-0123".into(),
            edition: Edition::E2021,
            root: "src/lib.rs".into(),
            directory: "/work/alpha".into(),
            stable: true,
            debug_assertions: true,
            overflow_checks: true,
            cfgs: vec!["feature=\"extra\"".into()],
            environment: vec![("CARGO_PKG_DESCRIPTION".into(), "two\nlines \\ here".into())],
            externs: vec![("renamed".into(), "/work/target/libbeta-1.rmeta".into())],
            search: vec!["native=/opt/lib".into()],
            libraries: vec!["static=z".into()],
            host: None,
        };
        let text = recipe.render().map_err(|error| error.message())?;
        assert_eq!(text.lines().count(), 15);
        assert!(text.contains("env CARGO_PKG_DESCRIPTION=two\\nlines \\\\ here\n"));
        assert_eq!(unescape(&escape("a\\b\nc\r")).as_deref(), Some("a\\b\nc\r"));
        assert_eq!(unescape("bad\\x"), None);
        Ok(())
    }
}
