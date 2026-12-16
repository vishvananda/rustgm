use crate::identifier;
use crate::lexer::{Kind, Lexed, Lexer, Token};
use crate::literal::{Literal, StringKind};

use super::super::definition::metavars::{Operation, Part};
use super::{
    GeneratedIdent, Parent, Piece, RepeatId, Result, Transcriber, VariableId, error, macro_index,
};

impl Transcriber<'_> {
    pub(super) fn metavar(&mut self, id: u32) -> Result<()> {
        let program = self
            .definition
            .metavars
            .as_ref()
            .ok_or_else(|| error(self.offset, "missing macro metavariable expression"))?;
        let expression = program.expressions[id as usize];
        let number = match expression.op {
            Operation::Ignore => return Ok(()),
            Operation::Index(depth) => self.repetition_number(&self.indices, depth)?,
            Operation::Length(depth) => self.repetition_number(
                self.lengths
                    .as_ref()
                    .ok_or_else(|| error(self.offset, "missing macro repetition lengths"))?,
                depth,
            )?,
            Operation::Count(variable, depth) => self.count_variable(variable, depth)?,
            Operation::Concat { first, end } => {
                let mut text = String::new();
                for &part in &program.concat_parts[first as usize..end as usize] {
                    self.charge(1)?;
                    self.concat_part(&mut text, part)?;
                }
                let mut chars = text.chars();
                if !chars.next().is_some_and(identifier::is_start)
                    || !chars.all(identifier::is_continue)
                {
                    return Err(error(
                        self.offset,
                        "concat does not produce a valid identifier",
                    ));
                }
                let id = macro_index(self.generated.len(), self.offset)?;
                self.generated.push(GeneratedIdent {
                    origin: expression.span,
                    text,
                });
                self.pieces.push(Piece::Generated(id));
                return Ok(());
            }
        };
        self.pieces.push(Piece::Integer(id, number));
        Ok(())
    }

    fn repetition_number(&self, stack: &[u32], depth: u8) -> Result<u32> {
        stack
            .iter()
            .rev()
            .nth(usize::from(depth))
            .copied()
            .ok_or_else(|| error(self.offset, "macro repetition depth is out of bounds"))
    }

    fn count_variable(&mut self, variable: VariableId, depth: u8) -> Result<u32> {
        let invalid = || {
            error(
                self.offset,
                "count requires an enclosing matched repetition at the requested depth",
            )
        };
        let mut repeat = self.definition.variables[variable as usize].repeat;
        for _ in 0..depth {
            repeat = self.definition.repeats[repeat.ok_or_else(invalid)? as usize].parent;
        }
        let mut path = Vec::new();
        while let Some(id) = repeat {
            let metadata = &self.definition.repeats[id as usize];
            if (metadata.depth as usize) < self.indices.len() {
                break;
            }
            path.push(id);
            repeat = metadata.parent;
        }
        if path.is_empty() {
            return Err(invalid());
        }
        let parent = self
            .bindings
            .instance(self.definition, repeat, &self.indices, self.offset)?;
        self.count_groups(&path, parent)
    }

    fn count_groups(&mut self, path: &[RepeatId], parent: Parent) -> Result<u32> {
        self.charge(1)?;
        let (&id, path) = path
            .split_last()
            .ok_or_else(|| error(self.offset, "missing macro repetition for count"))?;
        let Some(group) = self.bindings.group(id, parent) else {
            return Ok(0);
        };
        if path.is_empty() {
            return Ok(group.len);
        }
        let mut total: u32 = 0;
        for index in group.first..group.first + group.len as usize {
            let count = self.count_groups(path, self.bindings.order[index])?;
            total = total
                .checked_add(count)
                .ok_or_else(|| error(self.offset, "macro count exceeds the repetition limit"))?;
        }
        Ok(total)
    }

    fn concat_part(&self, out: &mut String, part: Part) -> Result<()> {
        let (definition, invocation, input) = self.sources;
        let invalid = || {
            error(
                self.offset,
                "concat requires identifiers or string literals",
            )
        };
        let (source, lexed) = match part {
            Part::Token(token) => (
                definition,
                Lexed {
                    token: Token {
                        kind: token.kind,
                        span: token.span,
                    },
                    suffix_start: token.span.end,
                },
            ),
            Part::Variable(variable) => {
                let capture = &self.matched.captures[self.capture(variable)? as usize];
                let first = input.token(capture.start).ok_or_else(invalid)?;
                if first.is_generated() {
                    return Err(invalid());
                }
                let span = input.capture_span(capture.start, capture.end);
                let lexed = if first.kind == Kind::OpaqueFragment
                    && capture.kind == super::super::FragmentKind::Literal
                {
                    Lexer::from_offset(invocation, span.start)
                        .next_significant()?
                        .ok_or_else(invalid)?
                } else {
                    first.lexed(capture.start.byte)
                };
                if lexed.token.span != span {
                    return Err(invalid());
                }
                (invocation, lexed)
            }
        };
        match lexed.token.kind {
            Kind::Identifier => out.push_str(source.spelling(lexed.token.span)),
            Kind::String | Kind::RawString if lexed.suffix_start == lexed.token.span.end => {
                let Some(Literal::String(StringKind::Utf8, decoded)) =
                    crate::literal::decode(source, lexed)?
                else {
                    return Err(invalid());
                };
                out.push_str(std::str::from_utf8(&decoded).map_err(|_| invalid())?);
            }
            Kind::RawIdentifier => {
                return Err(error(
                    self.offset,
                    "concat does not support raw identifiers",
                ));
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }
}
