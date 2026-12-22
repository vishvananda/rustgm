pub(crate) mod number;
mod store;
mod text;

use std::borrow::Cow;

use crate::lexer::{Kind, Lexed};
use crate::source::{Diagnostic, Source, Span};

use number::{Decimal, FloatType, Integer};
pub(crate) use store::{Store, StoreCheckpoint};
pub(crate) use text::utf8_spelling_offset;

#[derive(Clone, Copy)]
pub(crate) enum StringKind {
    Utf8,
    Bytes,
    C,
}

pub(crate) enum Literal<'source> {
    Integer(Integer),
    Float {
        decimal: Decimal<'source>,
        suffix: Option<FloatType>,
    },
    Character(char),
    Byte(u8),
    Boolean(bool),
    String(StringKind, Cow<'source, [u8]>),
}

impl Literal<'_> {
    /// Runtime representation and whether it needs C string backing storage.
    pub(crate) fn text_bytes(&self) -> Option<(Cow<'_, [u8]>, bool)> {
        let Self::String(kind, bytes) = self else {
            return None;
        };
        Some((runtime_text(*kind, bytes), matches!(kind, StringKind::C)))
    }
}

fn runtime_text(kind: StringKind, bytes: &[u8]) -> Cow<'_, [u8]> {
    match kind {
        StringKind::C => {
            let mut terminated = Vec::with_capacity(bytes.len() + 1);
            terminated.extend_from_slice(bytes);
            terminated.push(0);
            Cow::Owned(terminated)
        }
        _ => Cow::Borrowed(bytes),
    }
}

pub(crate) fn is_literal_kind(kind: Kind, spelling: &str) -> bool {
    match kind {
        Kind::Integer
        | Kind::Float
        | Kind::Character
        | Kind::Byte
        | Kind::String
        | Kind::RawString
        | Kind::ByteString
        | Kind::RawByteString
        | Kind::CString
        | Kind::RawCString => true,
        Kind::Identifier => matches!(spelling, "true" | "false"),
        _ => false,
    }
}

pub(crate) fn decode(source: &Source, lexed: Lexed) -> Result<Option<Literal<'_>>, Diagnostic> {
    decode_with_pool(source, lexed, None)
}

fn decode_with_pool<'source>(
    source: &'source Source,
    lexed: Lexed,
    pool: Option<&'source mut Vec<u8>>,
) -> Result<Option<Literal<'source>>, Diagnostic> {
    let token = lexed.token;
    let span = token.span;
    if token.kind == Kind::Identifier {
        return Ok(match source.spelling(span) {
            "true" => Some(Literal::Boolean(true)),
            "false" => Some(Literal::Boolean(false)),
            _ => None,
        });
    }

    let primary = Span {
        start: span.start,
        end: lexed.suffix_start,
    };
    let result = match token.kind {
        Kind::Integer | Kind::Float => number::decode(
            token.kind,
            source.spelling(primary),
            source.spelling(Span {
                start: primary.end,
                end: span.end,
            }),
            pool,
        ),
        Kind::Character
        | Kind::Byte
        | Kind::String
        | Kind::RawString
        | Kind::ByteString
        | Kind::RawByteString
        | Kind::CString
        | Kind::RawCString => {
            if primary.end == span.end {
                text::decode(token.kind, source.spelling(primary), pool)
            } else {
                Err("suffix on non-numeric literal")
            }
        }
        _ => return Ok(None),
    };
    result.map(Some).map_err(|message| Diagnostic {
        offset: span.start,
        message,
    })
}

fn hex_digit(byte: u8) -> Option<u8> {
    Some(match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => return None,
    })
}
