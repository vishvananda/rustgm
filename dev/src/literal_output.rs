use std::io::{self, BufWriter, Write};

use crate::lexer::Lexer;
use crate::literal::{self, Literal, StringKind};
use crate::source::{Diagnostic, Source, Span};
use crate::token_output::write_spelling;

pub(crate) fn emit(source: &Source, output: impl Write) -> io::Result<Option<Diagnostic>> {
    let mut output = BufWriter::new(output);
    let mut scanner = Lexer::new(source);
    let outcome = loop {
        let lexed = match scanner.next_with_suffix() {
            Ok(Some(lexed)) => lexed,
            Ok(None) => {
                writeln!(output, "eof {}", source.len())?;
                break None;
            }
            Err(error) => break Some(error),
        };
        let span = lexed.token.span;
        match literal::decode(source, lexed) {
            Ok(Some(value)) => write_literal(&mut output, span, &value)?,
            Ok(None) => {}
            Err(error) => break Some(error),
        }
    };
    output.flush()?;
    Ok(outcome)
}

pub(crate) fn write_literal(
    output: &mut impl Write,
    span: Span,
    value: &Literal<'_>,
) -> io::Result<()> {
    let Span { start, end } = span;
    match value {
        Literal::Integer(integer) => {
            let ty = integer.suffix.map_or("infer", |ty| ty.spelling());
            writeln!(output, "integer {start} {end} {ty} {}", integer.magnitude())
        }
        Literal::Float { decimal, suffix } => {
            if let Some(ty) = suffix {
                let bits = decimal.to_bits(*ty)?;
                writeln!(
                    output,
                    "float {start} {end} {} 0x{bits:0width$x}",
                    ty.spelling(),
                    width = ty.hex_digits()
                )
            } else {
                writeln!(
                    output,
                    "float {start} {end} infer \"{}\"",
                    decimal.spelling()
                )
            }
        }
        Literal::Character(ch) => {
            writeln!(output, "character {start} {end} U+{:06X}", u32::from(*ch))
        }
        Literal::Byte(byte) => writeln!(output, "byte {start} {end} 0x{byte:02x}"),
        Literal::Boolean(value) => writeln!(output, "boolean {start} {end} {value}"),
        Literal::String(kind, bytes) => {
            let (label, terminator) = match kind {
                StringKind::Utf8 => ("string", b"".as_slice()),
                StringKind::Bytes => ("byte-string", b"".as_slice()),
                StringKind::C => ("c-string", b"\\x00".as_slice()),
            };
            let count = bytes.len() + usize::from(!terminator.is_empty());
            write!(output, "{label} {start} {end} {count} \"")?;
            write_spelling(output, bytes.as_ref())?;
            output.write_all(terminator)?;
            output.write_all(b"\"\n")
        }
    }
}
