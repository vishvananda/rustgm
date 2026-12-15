use std::io::{self, BufWriter, Write};

use crate::lexer::{Kind, Lexer};
use crate::source::{Diagnostic, Source};

pub(crate) fn emit(source: &Source, output: impl Write) -> io::Result<Option<Diagnostic>> {
    let mut output = BufWriter::new(output);
    let mut lexer = Lexer::new(source);
    loop {
        match lexer.next_token() {
            Ok(Some(token)) => {
                let span = token.span;
                write!(
                    output,
                    "{} {} {} \"",
                    label(token.kind),
                    span.start,
                    span.end
                )?;
                write_spelling(&mut output, source.spelling(span).as_bytes())?;
                output.write_all(b"\"\n")?;
            }
            Ok(None) => {
                writeln!(output, "eof {}", source.len())?;
                output.flush()?;
                return Ok(None);
            }
            Err(error) => {
                output.flush()?;
                return Ok(Some(error));
            }
        }
    }
}

pub(crate) fn write_spelling(output: &mut impl Write, spelling: &[u8]) -> io::Result<()> {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut start = 0;
    for (index, &byte) in spelling.iter().enumerate() {
        let hex_escape;
        let escape: &[u8] = match byte {
            b'"' => b"\\\"",
            b'\\' => b"\\\\",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            b' '..=b'~' => continue,
            _ => {
                hex_escape = [
                    b'\\',
                    b'x',
                    HEX[(byte >> 4) as usize],
                    HEX[(byte & 15) as usize],
                ];
                &hex_escape
            }
        };
        output.write_all(&spelling[start..index])?;
        output.write_all(escape)?;
        start = index + 1;
    }
    output.write_all(&spelling[start..])
}

pub(crate) fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Whitespace => "whitespace",
        Kind::LineComment => "line-comment",
        Kind::BlockComment => "block-comment",
        Kind::InnerLineDoc => "inner-line-doc",
        Kind::OuterLineDoc => "outer-line-doc",
        Kind::InnerBlockDoc => "inner-block-doc",
        Kind::OuterBlockDoc => "outer-block-doc",
        Kind::Identifier => "identifier",
        Kind::RawIdentifier => "raw-identifier",
        Kind::Lifetime => "lifetime",
        Kind::RawLifetime => "raw-lifetime",
        Kind::UnknownPrefix => "unknown-prefix",
        Kind::Integer => "integer",
        Kind::Float => "float",
        Kind::Character => "character",
        Kind::Byte => "byte",
        Kind::String => "string",
        Kind::ByteString => "byte-string",
        Kind::CString => "c-string",
        Kind::RawString => "raw-string",
        Kind::RawByteString => "raw-byte-string",
        Kind::RawCString => "raw-c-string",
        Kind::Punctuation => "punctuation",
        Kind::OpaqueFragment => "opaque-fragment",
        Kind::CrateRoot => "crate-root",
    }
}
