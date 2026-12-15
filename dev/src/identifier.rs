use crate::edition::Edition;
use crate::lexer::Kind;

pub(crate) fn name(kind: Kind, spelling: &str) -> Option<&str> {
    name_in(kind, spelling, Edition::default())
}

pub(crate) fn name_in(kind: Kind, spelling: &str, edition: Edition) -> Option<&str> {
    match kind {
        Kind::RawIdentifier => {
            let name = &spelling[2..];
            (!matches!(name, "_" | "crate" | "self" | "Self" | "super")).then_some(name)
        }
        Kind::Identifier if !is_keyword(spelling, edition) => Some(spelling),
        _ => None,
    }
}

pub(crate) fn is_lifetime(kind: Kind, spelling: &str, in_type: bool, edition: Edition) -> bool {
    match kind {
        Kind::Lifetime => {
            let spelling = &spelling[1..];
            (in_type && matches!(spelling, "_" | "static"))
                || (!is_keyword(spelling, edition) && spelling.chars().next().is_some_and(is_start))
        }
        Kind::RawLifetime => name(Kind::RawIdentifier, &spelling[1..]).is_some(),
        _ => false,
    }
}

pub(crate) fn edition_keyword(spelling: &str) -> Option<Edition> {
    match spelling {
        "async" | "await" | "dyn" | "try" => Some(Edition::E2018),
        "gen" => Some(Edition::E2024),
        _ => None,
    }
}

pub(crate) fn is_keyword(spelling: &str, edition: Edition) -> bool {
    match spelling {
        "async" | "await" | "dyn" | "try" => edition >= Edition::E2018,
        "gen" => edition >= Edition::E2024,
        "_" | "as" | "break" | "const" | "continue" | "crate" | "else" | "enum" | "extern"
        | "false" | "fn" | "for" | "if" | "impl" | "in" | "let" | "loop" | "match" | "mod"
        | "move" | "mut" | "pub" | "ref" | "return" | "self" | "Self" | "static" | "struct"
        | "super" | "trait" | "true" | "type" | "unsafe" | "use" | "where" | "while"
        | "abstract" | "become" | "box" | "do" | "final" | "macro" | "override" | "priv"
        | "typeof" | "unsized" | "virtual" | "yield" => true,
        _ => false,
    }
}

pub(crate) fn is_start(ch: char) -> bool {
    if ch.is_ascii() {
        ch.is_ascii_alphabetic() || ch == '_'
    } else {
        unicode_ident::is_xid_start(ch)
    }
}

pub(crate) fn is_continue(ch: char) -> bool {
    if ch.is_ascii() {
        ch.is_ascii_alphanumeric() || ch == '_'
    } else {
        // Rust's identifier profile excludes the join controls from XID_Continue.
        !matches!(ch, '\u{200c}' | '\u{200d}') && unicode_ident::is_xid_continue(ch)
    }
}
