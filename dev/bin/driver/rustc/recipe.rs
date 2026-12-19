//! Library recipes: what `RustGM` writes at a library's `.rlib` and `.rmeta`
//! names. Only `RustGM` reads them, as rustc reads only its own libraries.
//!
//! A recipe is a text file: the format line, then one `KEY VALUE` line per
//! field, values escaped so that each stays on its line. It holds what a
//! later session needs to compile the crate again: its guest options, its
//! environment, its dependencies' recipe paths and its native link
//! directives.
use std::path::{Path, PathBuf};

use super::Error;
use crate::edition::Edition;

const FORMAT: &str = "rustgm-recipe/1";

pub(super) struct Recipe {
    pub(super) crate_name: String,
    // The crate name and `-C extra-filename`: Cargo's unit identity.
    pub(super) unit: String,
    pub(super) edition: Edition,
    pub(super) root: PathBuf,
    // Whether `#![feature]` is E0554, as on the stable channel.
    pub(super) stable: bool,
    pub(super) debug_assertions: bool,
    pub(super) cfgs: Vec<String>,
    pub(super) environment: Vec<(String, String)>,
    // `--extern ALIAS=PATH`, each path a dependency's recipe.
    pub(super) externs: Vec<(String, PathBuf)>,
    // `-L` and `-l` as written, for the program that links the crate.
    pub(super) search: Vec<String>,
    pub(super) libraries: Vec<String>,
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

impl Recipe {
    pub(super) fn render(&self) -> Result<String, Error> {
        let mut lines = vec![FORMAT.to_owned()];
        let mut add = |key: &str, value: &str| lines.push(format!("{key} {}", escape(value)));
        add("crate-name", &self.crate_name);
        add("unit", &self.unit);
        add("edition", edition_name(self.edition));
        add("root", utf8(&self.root)?);
        add("channel", if self.stable { "stable" } else { "nightly" });
        add(
            "debug-assertions",
            if self.debug_assertions { "on" } else { "off" },
        );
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
        Ok(super::query::lines_text(&lines))
    }

    pub(super) fn load(path: &Path) -> Result<Self, Error> {
        let invalid = |reason: &str| {
            Error::usage(format!(
                "{} is not a RustGM library recipe: {reason}",
                path.display()
            ))
        };
        let text = std::fs::read_to_string(path).map_err(|error| {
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
            crate_name: String::new(),
            unit: String::new(),
            edition: Edition::E2015,
            root: PathBuf::new(),
            stable: true,
            debug_assertions: false,
            cfgs: Vec::new(),
            environment: Vec::new(),
            externs: Vec::new(),
            search: Vec::new(),
            libraries: Vec::new(),
        };
        for line in lines {
            let (key, value) = line.split_once(' ').ok_or_else(|| invalid(line))?;
            let value = unescape(value).ok_or_else(|| invalid(line))?;
            match key {
                "crate-name" => recipe.crate_name = value,
                "unit" => recipe.unit = value,
                "edition" => {
                    recipe.edition =
                        Edition::parse(value.as_bytes()).ok_or_else(|| invalid(line))?;
                }
                "root" => recipe.root = value.into(),
                "channel" => recipe.stable = value == "stable",
                "debug-assertions" => recipe.debug_assertions = value == "on",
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
                _ => return Err(invalid(line)),
            }
        }
        if recipe.crate_name.is_empty()
            || recipe.unit.is_empty()
            || recipe.root.as_os_str().is_empty()
        {
            return Err(invalid("a crate name, unit and root are required"));
        }
        Ok(recipe)
    }
}

/// The recipes `externs` reach, each after its dependencies and once, by
/// canonical path.
pub(super) fn closure(externs: &[(String, PathBuf)]) -> Result<Vec<(PathBuf, Recipe)>, Error> {
    fn visit(
        path: &Path,
        ordered: &mut Vec<(PathBuf, Recipe)>,
        active: &mut Vec<PathBuf>,
    ) -> Result<(), Error> {
        let canonical = std::fs::canonicalize(path).map_err(|error| {
            Error::usage(format!(
                "cannot find the library at {}: {error}",
                path.display()
            ))
        })?;
        if ordered.iter().any(|(seen, _)| *seen == canonical) {
            return Ok(());
        }
        if active.contains(&canonical) {
            return Err(Error::usage(format!(
                "the library recipes at {} depend on each other",
                path.display()
            )));
        }
        let recipe = Recipe::load(&canonical)?;
        active.push(canonical.clone());
        for (_, dependency) in &recipe.externs {
            visit(dependency, ordered, active)?;
        }
        active.pop();
        ordered.push((canonical, recipe));
        Ok(())
    }
    let mut ordered = Vec::new();
    for (_, path) in externs {
        visit(path, &mut ordered, &mut Vec::new())?;
    }
    Ok(ordered)
}

#[cfg(test)]
mod tests {
    use super::{Edition, Recipe, escape, unescape};

    #[test]
    fn recipes_keep_multiline_values_on_one_line() -> Result<(), String> {
        let recipe = Recipe {
            crate_name: "alpha".into(),
            unit: "alpha-0123".into(),
            edition: Edition::E2021,
            root: "/work/alpha/src/lib.rs".into(),
            stable: true,
            debug_assertions: true,
            cfgs: vec!["feature=\"extra\"".into()],
            environment: vec![("CARGO_PKG_DESCRIPTION".into(), "two\nlines \\ here".into())],
            externs: vec![("renamed".into(), "/work/target/libbeta-1.rmeta".into())],
            search: vec!["native=/opt/lib".into()],
            libraries: vec!["static=z".into()],
        };
        let text = recipe.render().map_err(|error| error.message())?;
        assert_eq!(text.lines().count(), 12);
        assert!(text.contains("env CARGO_PKG_DESCRIPTION=two\\nlines \\\\ here\n"));
        assert_eq!(unescape(&escape("a\\b\nc\r")).as_deref(), Some("a\\b\nc\r"));
        assert_eq!(unescape("bad\\x"), None);
        Ok(())
    }
}
