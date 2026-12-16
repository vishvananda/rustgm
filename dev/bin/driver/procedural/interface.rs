use crate::fasthash::{HashMap, HashSet};
use std::io::{self, Write};

use crate::driver::Failure;
use crate::interner::{NameId, Names};
use crate::lexer::Kind as Token;
use crate::source::{Diagnostic, Offset, Span};
use crate::syntax::configuration::NameAttribute;
use crate::syntax::items::{ItemKind, Visibility};
use crate::syntax::{Arena, Syntax};
use crate::token_tree::{Delimiter, Siblings, TreeKind};
use crate::{cfg, names, parser};

use super::{Kind, Options};

pub(super) const MAGIC: &[u8] = b"rustgm-proc-macro-interface/1\n";

struct Entry<'a> {
    kind: Kind,
    export: NameId,
    function: &'a str,
    helpers: Vec<NameId>,
    span: Span,
}

pub(in crate::driver) fn write_interface(
    input: &names::Input,
    cfg: &cfg::Options,
    crate_name: &str,
    options: &Options,
) -> Result<(), Failure> {
    let (Some(identity), Some(harness_path), Some(interface_path)) = (
        options.identity.as_deref(),
        options.harness_output.as_ref(),
        options.interface_output.as_ref(),
    ) else {
        return Err(Failure::Usage(
            "procedural macro interface requires identity and both output paths",
        ));
    };
    let mut names = Names::default();
    let entries = collect_entries(&input.source, cfg, &mut names)?;
    let io_error = |error| Failure::Write("procedural macro host", error);
    let mut harness = Vec::new();
    write_harness(&mut harness, identity, crate_name, &entries).map_err(io_error)?;
    let mut interface = Vec::new();
    let path = input.requested.as_os_str().as_encoded_bytes();
    write_entries(&mut interface, identity, crate_name, path, &entries, &names)
        .map_err(io_error)?;
    std::fs::write(harness_path, harness).map_err(io_error)?;
    std::fs::write(interface_path, interface).map_err(io_error)?;
    Ok(())
}

fn collect_entries<'a>(
    source: &'a crate::source::Source,
    cfg: &cfg::Options,
    names: &mut Names,
) -> Result<Vec<Entry<'a>>, Failure> {
    let (arena, root, configuration) =
        parser::parse_named_crate(source, cfg).map_err(Failure::Diagnostic)?;
    let root = configuration
        .active_node(&arena, root)
        .ok_or_else(|| diagnostic(0, "inactive procedural macro crate"))?;
    let Syntax::Crate(items) = arena.node(root).kind else {
        return Err(diagnostic(0, "expected a procedural macro crate"));
    };
    let mut attributes = HashMap::default();
    for &(owner, attribute) in &configuration.name_attributes {
        let NameAttribute::ProcMacro {
            offset,
            kind,
            group,
            valid,
        } = attribute
        else {
            continue;
        };
        let Some(owner) = configuration.active_node(&arena, owner) else {
            continue;
        };
        if !valid {
            return Err(diagnostic(offset, "invalid procedural macro attribute"));
        }
        if attributes.insert(owner, (offset, kind, group)).is_some() {
            return Err(diagnostic(offset, "repeated procedural macro attribute"));
        }
    }
    let mut entries = Vec::with_capacity(attributes.len());

    let mut exports = HashSet::default();
    for owner in arena.children(items) {
        let Some(node) = configuration.active_node(&arena, owner) else {
            continue;
        };
        let Some((offset, kind, group)) = attributes.remove(&node) else {
            continue;
        };
        let invalid = || diagnostic(offset, "procedural macro entries require public functions");
        let Syntax::Item(id, _) = arena.node(node).kind else {
            return Err(invalid());
        };
        let item = &arena.items.records[id.0 as usize];
        let ItemKind::Function {
            body: Some(_),
            parameters,
            result: Some(_),
            ..
        } = item.kind
        else {
            return Err(invalid());
        };
        if !matches!(item.visibility, Visibility::Public) {
            return Err(invalid());
        }
        let arity = if kind == Kind::Attribute { 2 } else { 1 };
        if arena.children(parameters).len() != arity || !item.generics.is_empty() {
            return Err(diagnostic(
                offset,
                "invalid procedural macro entry signature",
            ));
        }
        let span = item.name.ok_or_else(invalid)?;
        let function = source.spelling(span);
        let (export, helpers) = match group {
            Some(group) => derive(source, &arena, arena.forest.group_contents(group), names)
                .ok_or_else(|| diagnostic(offset, "invalid procedural macro derive signature"))?,
            None => (names.intern(function), Vec::new()),
        };
        if !exports.insert((kind, export)) {
            return Err(diagnostic(offset, "duplicate procedural macro export"));
        }
        entries.push(Entry {
            kind,
            export,
            function,
            helpers,
            span,
        });
    }
    if let Some(offset) = attributes.values().map(|entry| entry.0).min() {
        return Err(diagnostic(
            offset,
            "procedural macro entries belong at the crate root",
        ));
    }
    Ok(entries)
}

fn derive(
    source: &crate::source::Source,
    arena: &Arena,
    mut tokens: Siblings<'_>,
    names: &mut Names,
) -> Option<(NameId, Vec<NameId>)> {
    let mut word = |tokens: &mut Siblings<'_>| {
        let (_, tree) = tokens.next()?;
        let kind = tree.lexed()?.token.kind;
        crate::identifier::name_in(kind, source.spelling(tree.span), source.edition())
            .map(|name| names.intern(name))
    };
    let name = word(&mut tokens)?;
    let mut helpers = Vec::new();
    if tokens.eat(source, Token::Punctuation, ",") && tokens.peek().is_some() {
        if !tokens.eat(source, Token::Identifier, "attributes") {
            return None;
        }
        let (group, tree) = tokens.next()?;
        if !matches!(tree.kind, TreeKind::Group(Delimiter::Paren)) {
            return None;
        }
        let mut arguments = arena.forest.group_contents(group);
        let mut seen = HashSet::default();
        while arguments.peek().is_some() {
            let helper = word(&mut arguments)?;
            if seen.insert(helper) {
                helpers.push(helper);
            }
            if !arguments.eat(source, Token::Punctuation, ",") && arguments.peek().is_some() {
                return None;
            }
        }
        tokens.eat(source, Token::Punctuation, ",");
    }
    tokens.next().is_none().then_some((name, helpers))
}

fn write_harness(
    mut out: impl Write,
    identity: &str,
    crate_name: &str,
    entries: &[Entry<'_>],
) -> io::Result<()> {
    writeln!(out, "#![feature(proc_macro_internals)]")?;
    writeln!(out, "extern crate proc_macro;")?;
    writeln!(out, "extern crate {crate_name} as macros;")?;
    writeln!(out, "use proc_macro::bridge::client::Client;")?;
    writeln!(out, "static ENTRIES: &[Client] = &[")?;
    for entry in entries {
        let arity = if entry.kind == Kind::Attribute { 2 } else { 1 };
        writeln!(
            out,
            "    Client::expand{arity}(macros::{}),",
            entry.function
        )?;
    }
    writeln!(out, "];")?;
    writeln!(out, "fn main() -> std::process::ExitCode {{")?;
    writeln!(
        out,
        "    rustgm_proc_macro_server::serve(ENTRIES, {identity:?})"
    )?;
    writeln!(out, "}}")
}

fn write_entries(
    mut out: impl Write,
    identity: &str,
    crate_name: &str,
    path: &[u8],
    entries: &[Entry<'_>],
    names: &Names,
) -> io::Result<()> {
    out.write_all(MAGIC)?;
    bytes(&mut out, identity.as_bytes())?;
    bytes(&mut out, crate_name.as_bytes())?;
    bytes(&mut out, path)?;
    count(&mut out, entries.len())?;
    for entry in entries {
        out.write_all(&[entry.kind as u8])?;
        bytes(&mut out, names.get(entry.export).as_bytes())?;
        out.write_all(&entry.span.start.to_le_bytes())?;
        out.write_all(&entry.span.end.to_le_bytes())?;
        count(&mut out, entry.helpers.len())?;
        for &helper in &entry.helpers {
            bytes(&mut out, names.get(helper).as_bytes())?;
        }
    }
    Ok(())
}

fn count(out: &mut impl Write, len: usize) -> io::Result<()> {
    let len = u32::try_from(len).map_err(|_| io::Error::other("interface length exceeds u32"))?;
    out.write_all(&len.to_le_bytes())
}

fn bytes(out: &mut impl Write, value: &[u8]) -> io::Result<()> {
    count(out, value.len())?;
    out.write_all(value)
}

fn diagnostic(offset: Offset, message: &'static str) -> Failure {
    Failure::Diagnostic(Diagnostic { offset, message })
}
