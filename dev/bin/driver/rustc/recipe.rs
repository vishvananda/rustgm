//! A recipe records a unit's identity, options, externs and native links.
//! A Rust library embeds it in the directory of its compiled image. A
//! procedural macro leaves just the recipe naming its interface and host.
//! Values are escaped so each field occupies one line.
use std::path::{Path, PathBuf};

use super::Error;
use crate::driver::library::Image;
use crate::edition::Edition;
use crate::fasthash::{HashMap, HashSet};

const FORMAT: &str = "rustgm-recipe/3";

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

/// Record the provider seen when checking this edge. Even a fresh,
/// internally consistent rlib/rmeta pair may have replaced that build.
pub(super) struct Dependency {
    pub(super) alias: String,
    pub(super) path: PathBuf,
    pub(super) generation: Option<u64>,
}

pub(super) struct Recipe {
    // A compiled library keeps the same identity in every dependent's graph.
    pub(super) key: Option<String>,
    pub(super) image: Option<Image>,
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
    pub(super) externs: Vec<Dependency>,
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
        for dependency in &self.externs {
            let name = &dependency.alias;
            let path = utf8(&dependency.path)?;
            let generation = dependency
                .generation
                .map_or_else(String::new, |id| format!("{id:016x}"));
            add("extern", &format!("{name}@{generation}={path}"));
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
                    let (alias, id) = alias.split_once('@').ok_or_else(|| invalid(line))?;
                    let generation = if id.is_empty() {
                        None
                    } else {
                        Some(u64::from_str_radix(id, 16).map_err(|_| invalid(line))?)
                    };
                    recipe.externs.push(Dependency {
                        alias: alias.into(),
                        path: path.into(),
                        generation,
                    });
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
        if recipe.kind == RecipeKind::Library && (recipe.image.is_none() || recipe.key.is_none()) {
            return Err(invalid("missing compiled library; rebuild the dependency"));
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

/// Resolve each path once. A second path can denote the same unit, e.g.
/// Cargo sends an archive to one branch and metadata to another. Check
/// both directories before sharing a single entry in topological order.
#[derive(Default)]
pub(super) struct Closure {
    pub(super) libraries: Vec<Recipe>,
    macros: Vec<Recipe>,
    paths: HashMap<PathBuf, Position>,
    units: HashMap<PathBuf, Position>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Position {
    Library(usize),
    Macro(usize),
}

impl Closure {
    pub(super) fn new(externs: &mut [Dependency], link: bool) -> Result<Self, Error> {
        let mut closure = Self::default();
        let mut active = HashSet::default();
        for dependency in externs {
            let position = closure.visit(&dependency.path, &mut active, link)?;
            dependency.generation = closure.at(position).generation();
        }
        Ok(closure)
    }

    fn at(&self, position: Position) -> &Recipe {
        match position {
            Position::Library(index) => &self.libraries[index],
            Position::Macro(index) => &self.macros[index],
        }
    }

    pub(super) fn resolve(&self, path: &Path) -> Result<(Position, &Recipe), Error> {
        self.paths
            .get(path)
            .map(|&position| (position, self.at(position)))
            .ok_or_else(|| Error::usage(format!("{} is not in the session", path.display())))
    }

    fn visit(
        &mut self,
        path: &Path,
        active: &mut HashSet<PathBuf>,
        link: bool,
    ) -> Result<Position, Error> {
        if let Some(&position) = self.paths.get(path) {
            return Ok(position);
        }
        let canonical = canonical(path)?;
        let identity = unit_identity(&canonical);
        let recipe = Recipe::load(&canonical, link)?;
        let position = if let Some(&position) = self.units.get(&identity) {
            if self.at(position).generation() != recipe.generation() {
                return Err(mismatch(path));
            }
            position
        } else if recipe.kind == RecipeKind::ProcMacro {
            // A macro's dependencies are already linked into its host.
            if recipe.host.is_none() {
                return Err(Error::usage(format!(
                    "{} is a procedural-macro crate's metadata, not its built host",
                    path.display()
                )));
            }
            let position = Position::Macro(self.macros.len());
            self.macros.push(recipe);
            position
        } else {
            if !active.insert(identity.clone()) {
                return Err(Error::usage(format!(
                    "the library recipes at {} depend on each other",
                    path.display()
                )));
            }
            for dependency in &recipe.externs {
                let position = self.visit(&dependency.path, active, link)?;
                if self.at(position).generation() != dependency.generation {
                    return Err(mismatch(&dependency.path));
                }
            }
            active.remove(&identity);
            let position = Position::Library(self.libraries.len());
            self.libraries.push(recipe);
            position
        };
        self.units.insert(identity, position);
        self.paths.insert(path.to_owned(), position);
        Ok(position)
    }
}

impl Recipe {
    fn generation(&self) -> Option<u64> {
        self.image.as_ref()?.generation
    }
}

fn mismatch(path: &Path) -> Error {
    Error::usage(format!(
        "{} belongs to a different build; rebuild dependents",
        path.display()
    ))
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
    use super::{Dependency, Edition, Recipe, RecipeKind, escape, unescape};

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
            externs: vec![Dependency {
                alias: "renamed".into(),
                path: "/work/target/libbeta-1.rmeta".into(),
                generation: Some(42),
            }],
            search: vec!["native=/opt/lib".into()],
            libraries: vec!["static=z".into()],
            host: None,
        };
        let text = recipe.render().map_err(|error| error.message())?;
        assert_eq!(text.lines().count(), 15);
        assert!(text.contains("extern renamed@000000000000002a=/work/target/libbeta-1.rmeta\n"));
        assert!(text.contains("env CARGO_PKG_DESCRIPTION=two\\nlines \\\\ here\n"));
        assert_eq!(unescape(&escape("a\\b\nc\r")).as_deref(), Some("a\\b\nc\r"));
        assert_eq!(unescape("bad\\x"), None);
        Ok(())
    }
}
