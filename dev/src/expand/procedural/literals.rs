//! Literal spellings in the bridge's model: a kind, a symbol and a suffix.
//!
//! The symbol is the spelling without its prefix, quotes, hashes or suffix,
//! as rustc's `token::Lit` keeps it; escapes stay unprocessed.
use super::codec::{Literal, LiteralKind};
use crate::lex::token::Kind;

/// The bridge's view of one classified literal token.
#[must_use]
pub fn parts(kind: Kind, spelling: &str) -> Option<(LiteralKind, &str, Option<&str>)> {
    let (literal, body, rest) = match kind {
        Kind::Integer => return Some(number(spelling, false)),
        Kind::Float => return Some(number(spelling, true)),
        Kind::Character => quoted(spelling, "", '\'', LiteralKind::Char)?,
        Kind::Byte => quoted(spelling, "b", '\'', LiteralKind::Byte)?,
        Kind::String => quoted(spelling, "", '"', LiteralKind::Str)?,
        Kind::ByteString => quoted(spelling, "b", '"', LiteralKind::ByteStr)?,
        Kind::CString => quoted(spelling, "c", '"', LiteralKind::CStr)?,
        Kind::RawString => raw(spelling, "r", LiteralKind::StrRaw)?,
        Kind::RawByteString => raw(spelling, "br", LiteralKind::ByteStrRaw)?,
        Kind::RawCString => raw(spelling, "cr", LiteralKind::CStrRaw)?,
        _ => return None,
    };
    Some((literal, body, (!rest.is_empty()).then_some(rest)))
}

fn quoted<'a>(
    spelling: &'a str,
    prefix: &str,
    quote: char,
    kind: LiteralKind,
) -> Option<(LiteralKind, &'a str, &'a str)> {
    let inner = spelling.strip_prefix(prefix)?.strip_prefix(quote)?;
    // A suffix never holds a quote, so the last one closes the literal.
    let close = inner.rfind(quote)?;
    Some((kind, &inner[..close], &inner[close + 1..]))
}

fn raw<'a>(
    spelling: &'a str,
    prefix: &str,
    kind: fn(u8) -> LiteralKind,
) -> Option<(LiteralKind, &'a str, &'a str)> {
    let after = spelling.strip_prefix(prefix)?;
    let hashes = after.len() - after.trim_start_matches('#').len();
    let inner = after[hashes..].strip_prefix('"')?;
    let terminator = format!("\"{}", "#".repeat(hashes));
    let close = inner.rfind(&terminator)?;
    Some((
        kind(u8::try_from(hashes).ok()?),
        &inner[..close],
        &inner[close + terminator.len()..],
    ))
}

/// Digits and their suffix. A hexadecimal literal's digits include `a`-`f`;
/// a float's include its fraction and exponent.
fn number(spelling: &str, float: bool) -> (LiteralKind, &str, Option<&str>) {
    let bytes = spelling.as_bytes();
    let mut at = 0;
    let hexadecimal = !float && spelling.starts_with("0x");
    if !float && (hexadecimal || spelling.starts_with("0o") || spelling.starts_with("0b")) {
        at = 2;
    }
    let digit = |byte: u8| {
        byte == b'_' || byte.is_ascii_digit() || (hexadecimal && byte.is_ascii_hexdigit())
    };
    while bytes.get(at).copied().is_some_and(digit) {
        at += 1;
    }
    if float {
        if bytes.get(at) == Some(&b'.') {
            at += 1;
            while bytes.get(at).copied().is_some_and(digit) {
                at += 1;
            }
        }
        if matches!(bytes.get(at), Some(b'e' | b'E')) {
            at += 1;
            if matches!(bytes.get(at), Some(b'+' | b'-')) {
                at += 1;
            }
            while bytes.get(at).copied().is_some_and(digit) {
                at += 1;
            }
        }
    }
    let kind = if float {
        LiteralKind::Float
    } else {
        LiteralKind::Integer
    };
    let (symbol, suffix) = spelling.split_at(at);
    (kind, symbol, (!suffix.is_empty()).then_some(suffix))
}

/// A literal's source spelling.
#[must_use]
pub fn spelling(literal: &Literal) -> String {
    let symbol = literal.symbol.as_str();
    let raw = |prefix: &str, hashes: u8| {
        let hashes = "#".repeat(usize::from(hashes));
        format!("{prefix}{hashes}\"{symbol}\"{hashes}")
    };
    let mut text = match literal.kind {
        LiteralKind::Integer | LiteralKind::Float | LiteralKind::Error => symbol.to_owned(),
        LiteralKind::Char => format!("'{symbol}'"),
        LiteralKind::Byte => format!("b'{symbol}'"),
        LiteralKind::Str => format!("\"{symbol}\""),
        LiteralKind::ByteStr => format!("b\"{symbol}\""),
        LiteralKind::CStr => format!("c\"{symbol}\""),
        LiteralKind::StrRaw(hashes) => raw("r", hashes),
        LiteralKind::ByteStrRaw(hashes) => raw("br", hashes),
        LiteralKind::CStrRaw(hashes) => raw("cr", hashes),
    };
    if let Some(suffix) = &literal.suffix {
        text.push_str(suffix);
    }
    text
}
