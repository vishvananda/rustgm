use std::io::{self, BufWriter, Write};

use crate::source::Source;
use crate::token_output::{label, write_spelling};
use crate::token_tree::Style;

use super::{Expansion, Piece};

impl Expansion {
    pub(crate) fn write(&self, source: &Source, output: impl Write) -> io::Result<()> {
        let mut out = BufWriter::new(output);
        writeln!(out, "macro-matching 1")?;
        for (id, definition) in self.definitions.iter().enumerate() {
            let span = definition.span;
            write!(out, "definition {id} {} {} ", span.start, span.end)?;
            quote(&mut out, self.names.get(definition.name))?;
            writeln!(out, " rules {}", definition.rules.len())?;
        }
        let mut spelling = String::new();
        for (id, invocation) in self.invocations.iter().enumerate() {
            let span = invocation.span;
            let definition = invocation.definition;
            let matched = &invocation.matched;
            writeln!(
                out,
                "invocation {id} {} {} definition {definition} rule {}",
                span.start, span.end, matched.rule
            )?;
            for (id, capture) in matched.captures.iter().enumerate() {
                let (start, end) = (capture.start, capture.end);
                write!(
                    out,
                    "capture {id} {} {}:{} {}:{} ",
                    capture.kind.name(),
                    start.index,
                    start.byte,
                    end.index,
                    end.byte
                )?;
                spelling.clear();
                quote(
                    &mut out,
                    invocation
                        .input
                        .capture_spelling(source, start, end, &mut spelling)?,
                )?;
                let nodes = matched
                    .syntax(crate::source::output_index(id)?, source)
                    .map_or(0, |(syntax, _, _)| syntax.nodes);
                writeln!(out, " nodes {nodes}")?;
            }
            for piece in &invocation.pieces {
                match *piece {
                    Piece::Definition(token) => {
                        write!(out, "token definition {} ", label(token.kind))?;
                        quote(&mut out, source.spelling(token.span))?;
                        writeln!(out)?;
                    }
                    Piece::Invocation(_) | Piece::Lifetime(..) => {
                        let position = piece.invocation_position();
                        let token = invocation
                            .input
                            .token(position)
                            .ok_or(crate::source::Missing("matched invocation token"))?;
                        write!(out, "token invocation {} ", label(token.kind))?;
                        spelling.clear();
                        quote(
                            &mut out,
                            invocation
                                .input
                                .token_spelling(source, position, &mut spelling)?,
                        )?;
                        writeln!(out)?;
                    }
                    Piece::Opaque(id, _) => writeln!(out, "opaque {id}")?,
                    Piece::Crate(origin) => {
                        debug_assert!(
                            invocation.span.start <= source.len() && origin.start < origin.end
                        );
                        writeln!(out, "crate definition {definition}")?;
                    }
                    Piece::Doc(id) => {
                        let doc = self.definitions[definition as usize].document(id);
                        write!(out, "doc definition inner={} ", doc.style == Style::Inner)?;
                        quote(&mut out, source.spelling(doc.body))?;
                        writeln!(out)?;
                    }
                    Piece::Integer(_, value) => {
                        writeln!(out, "token generated integer \"{value}\"")?;
                    }
                    Piece::Generated(id) => {
                        write!(out, "token generated identifier ")?;
                        quote(&mut out, &invocation.generated[id as usize].text)?;
                        writeln!(out)?;
                    }
                }
            }
            writeln!(out, "end-invocation parser-calls {}", matched.parser_calls)?;
        }
        writeln!(
            out,
            "end-macro-matching definitions {} invocations {}",
            self.definitions.len(),
            self.invocations.len()
        )?;
        out.flush()
    }
}

fn quote(out: &mut impl Write, text: &str) -> io::Result<()> {
    out.write_all(b"\"")?;
    write_spelling(out, text.as_bytes())?;
    out.write_all(b"\"")
}
