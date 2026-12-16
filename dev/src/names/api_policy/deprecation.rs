use std::collections::hash_map::Entry;

use crate::syntax::configuration::DeprecationInput;
use crate::token_tree::{Delimiter, TreeKind};

use super::{Error, Graph, HashMap, Offset, Result, Site, Token, string_value};

pub(super) fn record(
    graph: &Graph,
    deprecations: &mut HashMap<Site, (Box<str>, bool)>,
    site: Site,
    offset: Offset,
    input: DeprecationInput,
    unsafe_wrapped: bool,
) -> Result {
    let error = |message| Error::new(site.file, offset, message);
    if unsafe_wrapped {
        return Err(error("deprecated is not an unsafe attribute"));
    }
    let Entry::Vacant(entry) = deprecations.entry(site) else {
        return Err(error("duplicate deprecated attribute"));
    };
    let file = graph.modules.file(site.file);
    let mut since = None;
    let mut note = None;
    let mut suggestion = None;
    let mut suggestion_at = None;
    let string_error = || error("attribute requires a string literal");
    match input {
        DeprecationInput::Word => {}
        DeprecationInput::Value(token) => {
            note = Some(
                token
                    .and_then(|id| string_value(file, id))
                    .ok_or_else(string_error)?,
            );
        }
        DeprecationInput::Group(group) => {
            let malformed = || error("deprecated requires unique named string arguments");
            if !matches!(
                file.arena.forest.nodes[group as usize].kind,
                TreeKind::Group(Delimiter::Paren)
            ) {
                return Err(malformed());
            }
            let mut terms = file.arena.forest.group_contents(group);
            while let Some((_, name)) = terms.next() {
                let slot = match file.source.spelling(name.span) {
                    "since" => &mut since,
                    "note" => &mut note,
                    "suggestion" => {
                        suggestion_at = Some(name.span.start);
                        &mut suggestion
                    }
                    _ => return Err(malformed()),
                };
                if slot.is_some() || !terms.eat(&file.source, Token::Punctuation, "=") {
                    return Err(malformed());
                }
                *slot = Some(
                    terms
                        .next()
                        .and_then(|(id, _)| string_value(file, id))
                        .ok_or_else(string_error)?,
                );
                if terms.peek().is_some() && !terms.eat(&file.source, Token::Punctuation, ",") {
                    return Err(malformed());
                }
            }
        }
    }
    if let Some(at) = suggestion_at
        && !graph.requests_feature("deprecated_suggestion")
    {
        return Err(Error::new(
            site.file,
            at,
            "deprecation suggestion requires deprecated_suggestion",
        )
        .at_expanded_location());
    }
    let future = if graph.requests_feature("staged_api") {
        let since = since
            .as_deref()
            .ok_or_else(|| error("staged deprecation requires its since field"))?;
        if note.is_none() {
            return Err(error("staged deprecation requires its note field"));
        }
        match since {
            "TBD" => true,
            "CURRENT_RUSTC_VERSION" => false,
            version => scheduled_version(version)
                .ok_or_else(|| error("staged deprecation requires a valid version or exact TBD"))?,
        }
    } else {
        since.as_deref() == Some("TBD")
    };
    entry.insert((note.unwrap_or_default(), future));
    Ok(())
}

fn scheduled_version(version: &str) -> Option<bool> {
    let mut parts = version.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    let patch: u32 = parts.next().unwrap_or("0").parse().ok()?;
    parts
        .next()
        .is_none()
        .then_some((major, minor, patch) > (1, 98, 0))
}
