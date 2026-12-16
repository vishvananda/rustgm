use crate::source::{Diagnostic, Offset, Source, Span};
use crate::{edition::Edition, identifier};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Kind {
    Whitespace,
    LineComment,
    BlockComment,
    InnerLineDoc,
    OuterLineDoc,
    InnerBlockDoc,
    OuterBlockDoc,
    Identifier,
    RawIdentifier,
    Lifetime,
    RawLifetime,
    UnknownPrefix,
    Integer,
    Float,
    Character,
    Byte,
    String,
    ByteString,
    CString,
    RawString,
    RawByteString,
    RawCString,
    Punctuation,
    OpaqueFragment,
    CrateRoot,
}

impl Kind {
    pub(crate) fn is_trivia(self) -> bool {
        matches!(
            self,
            Self::Whitespace | Self::LineComment | Self::BlockComment
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) span: Span,
    pub(crate) kind: Kind,
}

#[derive(Clone, Copy)]
pub(crate) struct Lexed {
    pub(crate) token: Token,
    pub(crate) suffix_start: Offset,
}

pub(crate) struct Lexer<'source> {
    text: &'source str,
    offset: Offset,
    edition: Edition,
}

impl<'source> Lexer<'source> {
    pub(crate) fn new(source: &'source Source) -> Self {
        const BOM: &str = "\u{feff}";
        let text = source.text();
        let mut offset = if text.starts_with(BOM) { BOM.len() } else { 0 };
        if is_shebang(&text[offset..]) {
            offset += line_end(&text[offset..]);
        }
        Self {
            text,
            offset: offset as Offset,
            edition: source.edition(),
        }
    }

    pub(crate) fn fragment(source: &'source Source) -> Self {
        Self::from_offset(source, 0)
    }

    pub(crate) fn from_offset(source: &'source Source, offset: Offset) -> Self {
        Self {
            text: source.text(),
            offset,
            edition: source.edition(),
        }
    }

    #[inline]
    pub(crate) fn next_significant(&mut self) -> Result<Option<Lexed>, Diagnostic> {
        loop {
            match self.next_with_suffix()? {
                Some(item) if item.token.kind.is_trivia() => {}
                item => return Ok(item),
            }
        }
    }

    pub(crate) fn included_expression(source: &'source Source) -> Self {
        let text = source.text();
        Self {
            text,
            offset: if text.starts_with('\u{feff}') { 3 } else { 0 },
            edition: source.edition(),
        }
    }

    #[inline]
    pub(crate) fn next_token(&mut self) -> Result<Option<Token>, Diagnostic> {
        self.next_with_suffix()
            .map(|item| item.map(|item| item.token))
    }

    #[inline]
    pub(crate) fn next_with_suffix(&mut self) -> Result<Option<Lexed>, Diagnostic> {
        let rest = &self.text[self.offset as usize..];
        let Some(first) = rest.chars().next() else {
            return Ok(None);
        };
        let start = self.offset;
        // Scanners report errors relative to the start of this token.
        let scanned = scan_token(rest, first, self.edition).map_err(|mut error| {
            error.offset += start;
            error
        })?;
        self.offset += scanned.len();
        let span = Span {
            start,
            end: self.offset,
        };
        Ok(Some(Lexed {
            token: Token {
                span,
                kind: scanned.kind,
            },
            suffix_start: span.end - scanned.suffix_len(),
        }))
    }
}

struct Scanned {
    kind: Kind,
    // The low word is the token length and the high word is its suffix length.
    // Both fit in 32 bits because Source bounds the normalized byte length.
    lengths: u64,
}

impl Scanned {
    fn plain(kind: Kind, end: usize) -> Self {
        Self {
            kind,
            lengths: end as u64,
        }
    }

    fn literal(text: &str, kind: Kind, body_end: usize) -> Self {
        let end = suffix_end(text, body_end);
        Self {
            kind,
            lengths: (((end - body_end) as u64) << 32) | end as u64,
        }
    }

    fn len(&self) -> Offset {
        self.lengths as Offset
    }

    fn suffix_len(&self) -> Offset {
        (self.lengths >> 32) as Offset
    }
}

#[inline]
fn scan_token(text: &str, first: char, edition: Edition) -> Result<Scanned, Diagnostic> {
    if let Some(kind) = trivia_kind(text, first) {
        return Ok(Scanned::plain(kind, trivia_len(text, kind)?));
    }

    let token = match text.as_bytes() {
        [b'r', b'#', ..] if starts_identifier(&text[2..]) => {
            Scanned::plain(Kind::RawIdentifier, word_end(text, 2))
        }
        [b'r', b'"' | b'#', ..] => return raw_string(text, 1, Kind::RawString),
        [b'b', b'r', b'"' | b'#', ..] => return raw_string(text, 2, Kind::RawByteString),
        [b'c', b'r', b'"' | b'#', ..] if edition >= Edition::E2021 => {
            return raw_string(text, 2, Kind::RawCString);
        }
        [b'b', b'\'', ..] => return quoted(text, 1, Kind::Byte),
        [b'b', b'"', ..] => return quoted(text, 1, Kind::ByteString),
        [b'c', b'"', ..] if edition >= Edition::E2021 => return quoted(text, 1, Kind::CString),
        [b'"', ..] => return quoted(text, 0, Kind::String),
        [b'\'', ..] => return apostrophe(text, edition),
        [b'0'..=b'9', ..] => number(text),
        _ if identifier::is_start(first) => {
            let end = word_end(text, first.len_utf8());
            let kind = match text.as_bytes().get(end) {
                Some(b'#' | b'\'' | b'"') if edition >= Edition::E2021 => Kind::UnknownPrefix,
                _ => Kind::Identifier,
            };
            Scanned::plain(kind, end)
        }
        bytes => match punctuation_len(bytes) {
            Some(len) => Scanned::plain(Kind::Punctuation, len),
            None => return Err(error(0, "unknown token start")),
        },
    };
    Ok(token)
}

fn is_shebang(text: &str) -> bool {
    let Some(mut rest) = text.strip_prefix("#!") else {
        return false;
    };
    while let Some(first) = rest.chars().next() {
        match trivia_kind(rest, first) {
            Some(kind @ (Kind::Whitespace | Kind::LineComment | Kind::BlockComment)) => {
                let Ok(len) = trivia_len(rest, kind) else {
                    return true;
                };
                rest = &rest[len..];
            }
            _ => return first != '[',
        }
    }
    true
}

fn trivia_kind(text: &str, first: char) -> Option<Kind> {
    let bytes = text.as_bytes();
    Some(match bytes {
        [b'/', b'/', b'!', ..] => Kind::InnerLineDoc,
        [b'/', b'/', b'/', ..] if bytes.get(3) != Some(&b'/') => Kind::OuterLineDoc,
        [b'/', b'/', ..] => Kind::LineComment,
        [b'/', b'*', b'!', ..] => Kind::InnerBlockDoc,
        [b'/', b'*', b'*', ..] if !matches!(bytes.get(3), Some(b'*' | b'/')) => Kind::OuterBlockDoc,
        [b'/', b'*', ..] => Kind::BlockComment,
        _ if is_whitespace(first) => Kind::Whitespace,
        _ => return None,
    })
}

fn trivia_len(text: &str, kind: Kind) -> Result<usize, Diagnostic> {
    match kind {
        Kind::Whitespace => Ok(text.find(|ch| !is_whitespace(ch)).unwrap_or(text.len())),
        Kind::LineComment | Kind::InnerLineDoc | Kind::OuterLineDoc => Ok(line_end(text)),
        Kind::BlockComment | Kind::InnerBlockDoc | Kind::OuterBlockDoc => {
            block_comment_end(text.as_bytes())
        }
        _ => unreachable!(),
    }
}

fn is_whitespace(ch: char) -> bool {
    matches!(ch, '\t'..='\r' | ' ' | '\u{85}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{2029}')
}

fn line_end(text: &str) -> usize {
    text.find('\n').unwrap_or(text.len())
}

fn block_comment_end(bytes: &[u8]) -> Result<usize, Diagnostic> {
    let mut depth = 1usize;
    let mut end = 2;
    while end + 1 < bytes.len() {
        match (bytes[end], bytes[end + 1]) {
            (b'/', b'*') => {
                depth += 1;
                end += 2;
            }
            (b'*', b'/') => {
                depth -= 1;
                end += 2;
                if depth == 0 {
                    return Ok(end);
                }
            }
            _ => end += 1,
        }
    }
    Err(error(0, "unterminated block comment"))
}

fn starts_identifier(text: &str) -> bool {
    text.chars().next().is_some_and(identifier::is_start)
}

fn word_end(text: &str, start: usize) -> usize {
    text[start..]
        .find(|ch| !identifier::is_continue(ch))
        .map_or(text.len(), |i| start + i)
}

fn suffix_end(text: &str, start: usize) -> usize {
    if starts_identifier(&text[start..]) {
        word_end(text, start)
    } else {
        start
    }
}

fn apostrophe(text: &str, edition: Edition) -> Result<Scanned, Diagnostic> {
    let bytes = text.as_bytes();
    if edition >= Edition::E2021 && text.starts_with("'r#") && starts_identifier(&text[3..]) {
        let end = word_end(text, 3);
        if bytes.get(end) == Some(&b'\'') {
            return Ok(Scanned::literal(text, Kind::Character, end + 1));
        }
        return Ok(Scanned::plain(Kind::RawLifetime, end));
    }

    let Some(first) = text[1..].chars().next() else {
        return quoted(text, 0, Kind::Character);
    };
    if identifier::is_start(first) || first.is_ascii_digit() {
        let end = word_end(text, 1 + first.len_utf8());
        return Ok(match bytes.get(end) {
            Some(b'\'') => Scanned::literal(text, Kind::Character, end + 1),
            Some(b'#') if edition >= Edition::E2021 && !first.is_ascii_digit() => {
                Scanned::plain(Kind::UnknownPrefix, end)
            }
            _ => Scanned::plain(Kind::Lifetime, end),
        });
    }
    quoted(text, 0, Kind::Character)
}

fn quoted(text: &str, prefix: u8, kind: Kind) -> Result<Scanned, Diagnostic> {
    let bytes = text.as_bytes();
    let opening = usize::from(prefix);
    let quote = bytes[opening];
    let mut end = opening + 1;
    if quote == b'\''
        && let Some(ch) = text[end..].chars().next()
        && ch != '\\'
        && bytes.get(end + ch.len_utf8()) == Some(&quote)
    {
        // The one-scalar form includes '/' and an unescaped apostrophe.
        // PA2 checks whether that scalar is legal in the literal body.
        return Ok(Scanned::literal(text, kind, end + ch.len_utf8() + 1));
    }
    while let Some(&byte) = bytes.get(end) {
        if byte == quote {
            return Ok(Scanned::literal(text, kind, end + 1));
        }
        if quote == b'\'' && (byte == b'/' || (byte == b'\n' && bytes.get(end + 1) != Some(&quote)))
        {
            break;
        }
        end += if byte == b'\\' { 2 } else { 1 };
    }
    Err(error(Offset::from(prefix), "unterminated quoted literal"))
}

fn raw_string(text: &str, prefix: usize, kind: Kind) -> Result<Scanned, Diagnostic> {
    let bytes = text.as_bytes();
    let mut opening = prefix;
    while bytes.get(opening) == Some(&b'#') {
        opening += 1;
        if opening - prefix > 255 {
            return Err(error(0, "raw string has more than 255 delimiter hashes"));
        }
    }
    if bytes.get(opening) == Some(&b'"') {
        let hashes = &bytes[prefix..opening];
        let mut end = opening + 1;
        while let Some(quote) = text[end..].find('"') {
            end += quote + 1;
            if bytes[end..].starts_with(hashes) {
                return Ok(Scanned::literal(text, kind, end + hashes.len()));
            }
        }
    }
    Err(error(0, "unterminated raw string"))
}

fn number(text: &str) -> Scanned {
    let bytes = text.as_bytes();
    // Binary and octal bodies retain out-of-radix digits for literal decoding.
    let (radix, start) = radix_prefix(bytes).map_or((10, 0), |radix| (radix, 2));
    let (mut end, has_digits) = digits(bytes, start, radix == 16);
    if !has_digits {
        return Scanned::literal(text, Kind::Integer, end);
    }

    let mut kind = Kind::Integer;
    if bytes.get(end) == Some(&b'.')
        && bytes.get(end + 1) != Some(&b'.')
        && !starts_identifier(&text[end + 1..])
    {
        kind = Kind::Float;
        end += 1;
        if !matches!(bytes.get(end), Some(b'0'..=b'9')) {
            return Scanned::plain(kind, end);
        }
        (end, _) = digits(bytes, end, false);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        kind = Kind::Float;
        end += 1;
        if matches!(bytes.get(end), Some(b'+' | b'-')) {
            end += 1;
        }
        (end, _) = digits(bytes, end, false);
    }
    Scanned::literal(text, kind, end)
}

pub(crate) fn radix_prefix(bytes: &[u8]) -> Option<u8> {
    match bytes {
        [b'0', b'x', ..] => Some(16),
        [b'0', b'o', ..] => Some(8),
        [b'0', b'b', ..] => Some(2),
        _ => None,
    }
}

fn digits(bytes: &[u8], start: usize, hex: bool) -> (usize, bool) {
    let mut end = start;
    let mut has_digits = false;
    while let Some(&byte) = bytes.get(end) {
        match byte {
            b'_' => (),
            b'0'..=b'9' => has_digits = true,
            b'a'..=b'f' | b'A'..=b'F' if hex => has_digits = true,
            _ => break,
        }
        end += 1;
    }
    (end, has_digits)
}

pub(crate) fn punctuation_len(bytes: &[u8]) -> Option<usize> {
    let first = bytes[0];
    let second = bytes.get(1).copied().unwrap_or_default();
    match (first, second) {
        (b'.', b'.') => match bytes.get(2) {
            Some(b'.' | b'=') => Some(3),
            _ => Some(2),
        },
        (b'<', b'<') | (b'>', b'>') => {
            if bytes.get(2) == Some(&b'=') {
                Some(3)
            } else {
                Some(2)
            }
        }
        (
            b'!' | b'%' | b'&' | b'*' | b'+' | b'-' | b'/' | b'<' | b'=' | b'>' | b'^' | b'|',
            b'=',
        )
        | (b'&', b'&')
        | (b'|', b'|')
        | (b':', b':')
        | (b'-' | b'=', b'>')
        | (b'<', b'-') => Some(2),
        (
            b'!' | b'#' | b'$' | b'%' | b'&' | b'(' | b')' | b'*' | b'+' | b',' | b'-' | b'.'
            | b'/' | b':' | b';' | b'<' | b'=' | b'>' | b'?' | b'@' | b'[' | b']' | b'^' | b'{'
            | b'|' | b'}' | b'~',
            _,
        ) => Some(1),
        _ => None,
    }
}

fn error(offset: Offset, message: &'static str) -> Diagnostic {
    Diagnostic { offset, message }
}
