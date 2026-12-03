//! The interface artifact's text form.
//!
//! The first line is [`MAGIC`]. The header lines follow, then one line per
//! entry. Each line's fields are separated by single tab characters:
//!
//! - `crate`, then the crate name
//! - `edition`, then `2015`, `2018`, `2021` or `2024`
//! - `identity`, then the identity key
//! - `entry`, then the kind, the name, the function, the helpers, the line,
//!   the column and the path
//!
//! The kind is `bang`, `attribute` or `derive`. The helpers are a
//! comma-separated list, empty unless the entry is a derive. The path is last,
//! so that it may hold any character except a tab or a line break.
use super::{Entry, EntryKind, Interface, Location, valid_identity};
use crate::support::edition::Edition;
use std::fmt::Write as _;

pub const MAGIC: &str = "rustgm-proc-macro-interface-v1";
/// The most entries one interface may hold.
pub const MAX_ENTRIES: usize = 4096;

fn edition_word(edition: Edition) -> &'static str {
    match edition {
        Edition::Rust2015 => "2015",
        Edition::Rust2018 => "2018",
        Edition::Rust2021 => "2021",
        Edition::Rust2024 => "2024",
    }
}

fn plain(field: &str) -> bool {
    !field.is_empty() && !field.contains(['\t', '\n', '\r', ','])
}

/// # Errors
/// Rejects fields that the text form cannot hold.
pub fn render(interface: &Interface) -> Result<String, &'static str> {
    if !plain(&interface.crate_name) || !valid_identity(&interface.identity) {
        return Err("interface crate name or identity key cannot be recorded");
    }
    if interface.entries.len() > MAX_ENTRIES {
        return Err("procedural-macro crate has too many entries");
    }
    let mut text = format!(
        "{MAGIC}\ncrate\t{}\nedition\t{}\nidentity\t{}\n",
        interface.crate_name,
        edition_word(interface.edition),
        interface.identity
    );
    for entry in &interface.entries {
        let helpers = match &entry.kind {
            EntryKind::Derive { helpers } => {
                if !helpers.iter().all(|helper| plain(helper)) {
                    return Err("derive helper cannot be recorded");
                }
                helpers.join(",")
            }
            EntryKind::Bang | EntryKind::Attribute => String::new(),
        };
        let path = &entry.location.path;
        if !plain(&entry.name) || !plain(&entry.function) || path.contains(['\t', '\n', '\r']) {
            return Err("entry name or location cannot be recorded");
        }
        writeln!(
            text,
            "entry\t{}\t{}\t{}\t{helpers}\t{}\t{}\t{path}",
            entry.kind.word(),
            entry.name,
            entry.function,
            entry.location.line,
            entry.location.column,
        )
        .map_err(|_| "interface text formatting failed")?;
    }
    Ok(text)
}

fn field<'a>(line: Option<&'a str>, key: &str) -> Result<&'a str, &'static str> {
    line.and_then(|line| line.strip_prefix(key))
        .and_then(|rest| rest.strip_prefix('\t'))
        .filter(|value| plain(value))
        .ok_or("interface header is malformed")
}

fn entry(line: &str) -> Result<Entry, &'static str> {
    let malformed = "interface entry is malformed";
    let mut fields = line.splitn(8, '\t');
    if fields.next() != Some("entry") {
        return Err(malformed);
    }
    let (Some(kind), Some(name), Some(function), Some(helpers)) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return Err(malformed);
    };
    let (Some(line), Some(column), Some(path)) = (fields.next(), fields.next(), fields.next())
    else {
        return Err(malformed);
    };
    let kind = match (kind, helpers) {
        ("bang", "") => EntryKind::Bang,
        ("attribute", "") => EntryKind::Attribute,
        ("derive", "") => EntryKind::Derive {
            helpers: Vec::new(),
        },
        ("derive", helpers) => EntryKind::Derive {
            helpers: helpers.split(',').map(str::to_owned).collect(),
        },
        _ => return Err(malformed),
    };
    if !plain(name)
        || !plain(function)
        || matches!(&kind, EntryKind::Derive { helpers } if helpers.iter().any(String::is_empty))
    {
        return Err(malformed);
    }
    Ok(Entry {
        kind,
        name: name.to_owned(),
        function: function.to_owned(),
        location: Location {
            path: path.to_owned(),
            line: line.parse().map_err(|_| malformed)?,
            column: column.parse().map_err(|_| malformed)?,
        },
    })
}

/// # Errors
/// Rejects text that is not exactly one rendered interface.
pub fn parse(text: &str) -> Result<Interface, &'static str> {
    let mut lines = text
        .strip_suffix('\n')
        .ok_or("interface does not end with a line break")?
        .split('\n');
    if lines.next() != Some(MAGIC) {
        return Err("not a procedural-macro interface");
    }
    let crate_name = field(lines.next(), "crate")?.to_owned();
    let edition = match field(lines.next(), "edition")? {
        "2015" => Edition::Rust2015,
        "2018" => Edition::Rust2018,
        "2021" => Edition::Rust2021,
        "2024" => Edition::Rust2024,
        _ => return Err("interface edition is unknown"),
    };
    let identity = field(lines.next(), "identity")?.to_owned();
    if !valid_identity(&identity) {
        return Err("interface identity key is malformed");
    }
    let mut entries = Vec::new();
    for line in lines {
        if entries.len() == MAX_ENTRIES {
            return Err("procedural-macro crate has too many entries");
        }
        entries.push(entry(line)?);
    }
    Ok(Interface {
        crate_name,
        edition,
        identity,
        entries,
    })
}
