use std::borrow::Cow;

use crate::lexer::Kind;

use super::{Literal, StringKind, hex_digit};

pub(super) fn decode<'source>(
    kind: Kind,
    primary: &'source str,
    pool: Option<&'source mut Vec<u8>>,
) -> Result<Literal<'source>, &'static str> {
    match kind {
        Kind::Character => match single(&primary[1..primary.len() - 1], false)? {
            Escape::Byte(byte) => Ok(Literal::Character(char::from(byte))),
            Escape::Scalar(ch) => Ok(Literal::Character(ch)),
            Escape::Continue => unreachable!(),
        },
        Kind::Byte => match single(&primary[2..primary.len() - 1], true)? {
            Escape::Byte(byte) => Ok(Literal::Byte(byte)),
            _ => unreachable!(),
        },
        _ => {
            let flavor = match kind {
                Kind::String | Kind::RawString => StringKind::Utf8,
                Kind::ByteString | Kind::RawByteString => StringKind::Bytes,
                Kind::CString | Kind::RawCString => StringKind::C,
                _ => unreachable!(),
            };
            let (raw, opening, hashes) = match kind {
                Kind::String => (false, 0, 0),
                Kind::ByteString | Kind::CString => (false, 1, 0),
                _ => {
                    let opening = primary
                        .find('"')
                        .ok_or("missing raw literal opening quote")?;
                    let prefix = if kind == Kind::RawString { 1 } else { 2 };
                    (true, opening, opening - prefix)
                }
            };
            let body = &primary[opening + 1..primary.len() - hashes - 1];
            let bytes = match (special(body, flavor, raw), pool) {
                (None, _) => Cow::Borrowed(body.as_bytes()),
                (Some(index), Some(pool)) => {
                    let start = pool.len();
                    decode_special(body, flavor, index, pool, start, true)?;
                    Cow::Borrowed(&pool[start..])
                }
                (Some(index), None) => {
                    let mut decoded = Vec::new();
                    decode_special(body, flavor, index, &mut decoded, 0, false)?;
                    Cow::Owned(decoded)
                }
            };
            Ok(Literal::String(flavor, bytes))
        }
    }
}

/// Map a byte of an already decoded UTF-8 string back to its source
/// spelling. Only diagnostics need the map, so walk escapes on demand.
pub(crate) fn utf8_spelling_offset(spelling: &str, mut index: usize) -> Option<u32> {
    let start = spelling.find('"')? + 1;
    let mut rest = &spelling.as_bytes()[start..];
    if start == 1 {
        while let Some(plain) = rest.iter().position(|&byte| byte == b'\\') {
            if index < plain {
                break;
            }
            let (escaped, next) = escape(&rest[plain + 1..], false, true, true).ok()?;
            let length = match escaped {
                Escape::Byte(_) => 1,
                Escape::Scalar(ch) => ch.len_utf8(),
                Escape::Continue => 0,
            };
            if index < plain + length {
                index = plain;
                break;
            }
            index -= plain + length;
            rest = next;
        }
    }
    rest.get(index)?;
    u32::try_from(spelling.len() - rest.len() + index).ok()
}

fn single(body: &str, is_byte: bool) -> Result<Escape, &'static str> {
    let count_error = if is_byte {
        "byte literal must contain exactly one byte"
    } else {
        "character literal must contain exactly one scalar"
    };
    let (value, rest) = if let Some(escaped) = body.as_bytes().strip_prefix(b"\\") {
        escape(escaped, is_byte, !is_byte, false)?
    } else {
        let ch = body.chars().next().ok_or(count_error)?;
        let value = match ch {
            '\r' => return Err("bare carriage return in literal"),
            '\t' | '\n' | '\'' => return Err("character must be escaped"),
            ch if !is_byte => Escape::Scalar(ch),
            ch if ch.is_ascii() => Escape::Byte(ch as u8),
            _ => return Err("non-ASCII character in byte literal"),
        };
        (value, &body.as_bytes()[ch.len_utf8()..])
    };
    if !rest.is_empty() {
        return Err(count_error);
    }
    Ok(value)
}

// Keep escape decoding out of the common source-backed string path.
#[inline(never)]
fn decode_special(
    body: &str,
    kind: StringKind,
    mut index: usize,
    decoded: &mut Vec<u8>,
    start: usize,
    pooled: bool,
) -> Result<(), &'static str> {
    let mut remaining = body;
    let initial_capacity = start + body.len().min(256);
    loop {
        let error = match remaining.as_bytes()[index] {
            b'\r' => "bare carriage return in literal",
            0 => "NUL in C string",
            b'\\' => {
                let (value, rest) = escape(
                    &remaining.as_bytes()[index + 1..],
                    matches!(kind, StringKind::Bytes),
                    matches!(kind, StringKind::Utf8),
                    true,
                )?;
                let mut utf8 = [0; 4];
                let bytes = match value {
                    Escape::Byte(0) | Escape::Scalar('\0') if matches!(kind, StringKind::C) => {
                        return Err("NUL in C string");
                    }
                    Escape::Byte(ref byte) => std::slice::from_ref(byte),
                    Escape::Scalar(ch) => ch.encode_utf8(&mut utf8).as_bytes(),
                    Escape::Continue => &[],
                };
                let plain = &remaining.as_bytes()[..index];
                // Escapes consume only ASCII; the suffix still starts on a UTF-8 boundary.
                remaining = &remaining[remaining.len() - rest.len()..];
                let next = special(remaining, kind, false);
                let produced = plain.len() + bytes.len();
                if next.is_none() {
                    // The final size is known, even when a continuation discarded
                    // most of the input or a single escape came late in the body.
                    if pooled {
                        decoded.reserve(produced + remaining.len());
                    } else {
                        decoded.reserve_exact(produced + remaining.len());
                    }
                } else {
                    decoded.reserve(produced.max(initial_capacity.saturating_sub(decoded.len())));
                }
                decoded.extend_from_slice(plain);
                decoded.extend_from_slice(bytes);
                let Some(next) = next else {
                    decoded.extend_from_slice(rest);
                    return Ok(());
                };
                index = next;
                continue;
            }
            _ => "non-ASCII character in byte literal",
        };
        return Err(error);
    }
}

fn special(body: &str, kind: StringKind, raw: bool) -> Option<usize> {
    // Source is already UTF-8. Each marker is ASCII, so scanning bytes also
    // yields its character boundary.
    match (kind, raw) {
        (StringKind::Utf8, true) => body.find('\r'),
        (StringKind::Utf8, false) => body.bytes().position(|byte| matches!(byte, b'\r' | b'\\')),
        (StringKind::C, true) => body.bytes().position(|byte| matches!(byte, b'\r' | 0)),
        (StringKind::C, false) => body
            .bytes()
            .position(|byte| matches!(byte, b'\r' | 0 | b'\\')),
        (StringKind::Bytes, true) => body
            .bytes()
            .position(|byte| !byte.is_ascii() || byte == b'\r'),
        (StringKind::Bytes, false) => body
            .bytes()
            .position(|byte| !byte.is_ascii() || matches!(byte, b'\r' | b'\\')),
    }
}

enum Escape {
    Byte(u8),
    Scalar(char),
    Continue,
}

fn escape(
    bytes: &[u8],
    is_byte: bool,
    ascii_hex: bool,
    allow_continuation: bool,
) -> Result<(Escape, &[u8]), &'static str> {
    let (&code, rest) = bytes.split_first().ok_or("invalid escape")?;
    let byte = match code {
        b'0' => 0,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'\'' | b'"' | b'\\' => code,
        b'x' => {
            let ([first, second], rest) = rest
                .split_first_chunk::<2>()
                .ok_or("hex escape requires two digits")?;
            let high = hex_digit(*first).ok_or("invalid hex escape digit")?;
            let low = hex_digit(*second).ok_or("invalid hex escape digit")?;
            let byte = (high << 4) | low;
            if ascii_hex && !byte.is_ascii() {
                return Err("hex escape exceeds ASCII in Unicode literal");
            }
            return Ok((Escape::Byte(byte), rest));
        }
        b'u' => {
            if is_byte {
                return Err("Unicode escape in byte literal");
            }
            let (ch, rest) = unicode_escape(rest)?;
            return Ok((Escape::Scalar(ch), rest));
        }
        b'\n' if allow_continuation => {
            let skipped = rest
                .iter()
                .take_while(|&&byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
                .count();
            return Ok((Escape::Continue, &rest[skipped..]));
        }
        _ => return Err("invalid escape"),
    };
    Ok((Escape::Byte(byte), rest))
}

fn unicode_escape(bytes: &[u8]) -> Result<(char, &[u8]), &'static str> {
    let bytes = bytes
        .strip_prefix(b"{")
        .ok_or("Unicode escape requires braces")?;
    let mut digits = 0;
    let mut value = 0;
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'}' => {
                if digits == 0 {
                    return Err("Unicode escape has no digits");
                }
                let ch = char::from_u32(value).ok_or("Unicode escape is not a scalar value")?;
                return Ok((ch, &bytes[index + 1..]));
            }
            b'_' if digits > 0 => {}
            _ => {
                let digit = hex_digit(byte).ok_or("invalid Unicode escape digit")?;
                digits += 1;
                if digits > 6 {
                    return Err("Unicode escape has more than six digits");
                }
                value = (value << 4) | u32::from(digit);
            }
        }
    }
    Err("Unicode escape requires braces")
}
