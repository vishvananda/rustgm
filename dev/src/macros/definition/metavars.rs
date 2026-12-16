use crate::token_tree::Delimiter;

use super::{
    Compiler, Definition, Kind, LiteralToken, Offset, Result, Siblings, Span, Template, TreeKind,
    VariableId, error, macro_index,
};

#[derive(Clone, Copy)]
pub(in crate::macros) enum Part {
    Token(LiteralToken),
    Variable(VariableId),
}

#[derive(Clone, Copy)]
pub(in crate::macros) enum Operation {
    Ignore,
    Index(u8),
    Length(u8),
    Count(VariableId, u8),
    Concat { first: u32, end: u32 },
}

#[derive(Clone, Copy)]
pub(in crate::macros) struct Expression {
    pub(in crate::macros) op: Operation,
    pub(in crate::macros) span: Span,
}

#[derive(Default)]
pub(in crate::macros) struct Program {
    pub(in crate::macros) expressions: Vec<Expression>,
    pub(in crate::macros) concat_parts: Vec<Part>,
    pub(in crate::macros) uses_count: bool,
    pub(in crate::macros) uses_length: bool,
}

impl Definition {
    pub(crate) fn metavar_span(&self, id: u32) -> Option<Span> {
        Some(self.metavars.as_ref()?.expressions.get(id as usize)?.span)
    }

    pub(crate) fn metavar_features(&self) -> impl Iterator<Item = &'static str> {
        let ordinary = self.metavars.as_ref().is_some_and(|program| {
            program
                .expressions
                .iter()
                .any(|expression| !matches!(expression.op, Operation::Concat { .. }))
        });
        let concat = self
            .metavars
            .as_ref()
            .is_some_and(|program| !program.concat_parts.is_empty());
        [
            ordinary.then_some("macro_metavar_expr"),
            concat.then_some("macro_metavar_expr_concat"),
        ]
        .into_iter()
        .flatten()
    }
}

impl Compiler<'_> {
    pub(super) fn metavar_expression(
        &mut self,
        mut expression: Siblings<'_>,
        span: Span,
    ) -> Result<()> {
        let invalid = || error(span.start, "expected a macro metavariable expression");
        let (_, name) = expression.next().ok_or_else(invalid)?;
        let (id, group) = expression.next().ok_or_else(invalid)?;
        if !matches!(name.kind, TreeKind::Leaf(Kind::Identifier))
            || !matches!(group.kind, TreeKind::Group(Delimiter::Paren))
            || expression.next().is_some()
        {
            return Err(invalid());
        }
        let mut args = self.forest.group_contents(id);
        let op = match self.source.spelling(name.span) {
            "ignore" => {
                let variable = self.metavar_variable(&mut args, span.start)?;
                self.add_drivers(variable);
                Operation::Ignore
            }
            "index" => Operation::Index(self.metavar_depth(&mut args, span.start)?),
            "len" => Operation::Length(self.metavar_depth(&mut args, span.start)?),
            "count" => {
                let variable = self.metavar_variable(&mut args, span.start)?;
                let depth = if args.eat(self.source, Kind::Punctuation, ",") {
                    self.metavar_depth(&mut args, span.start)?
                } else {
                    0
                };
                Operation::Count(variable, depth)
            }
            "concat" => self.metavar_concat(&mut args, span.start)?,
            _ => {
                return Err(error(
                    name.span.start,
                    "unknown macro metavariable expression",
                ));
            }
        };
        if args.peek().is_some() {
            return Err(error(
                span.start,
                "unexpected macro metavariable expression operand",
            ));
        }
        let program = self.definition.metavars.get_or_insert_with(Box::default);
        program.uses_count |= matches!(op, Operation::Count(..));
        program.uses_length |= matches!(op, Operation::Length(_));
        let id = macro_index(program.expressions.len(), span.start)?;
        program.expressions.push(Expression { op, span });
        self.definition.template.push(Template::Metavar(id));
        Ok(())
    }

    fn metavar_variable(&mut self, args: &mut Siblings<'_>, offset: Offset) -> Result<VariableId> {
        let start = args.offset(offset);
        if !args.eat(self.source, Kind::Punctuation, "$") {
            return Err(error(start, "expected a macro metavariable"));
        }
        let (_, variable) = args
            .next()
            .ok_or_else(|| error(offset, "expected a macro metavariable"))?;
        let spelling = self.source.spelling(variable.span);
        self.variables
            .get(&self.names.intern(spelling))
            .copied()
            .ok_or_else(|| error(variable.span.start, "unknown macro metavariable"))
    }

    fn metavar_depth(&self, args: &mut Siblings<'_>, offset: Offset) -> Result<u8> {
        let Some((_, depth)) = args.next() else {
            return Ok(0);
        };
        let invalid = || {
            error(
                offset,
                "macro repetition depth requires an unsuffixed integer",
            )
        };
        if !matches!(depth.kind, TreeKind::Leaf(Kind::Integer)) {
            return Err(invalid());
        }
        self.source
            .spelling(depth.span)
            .parse()
            .map_err(|_| invalid())
    }

    fn metavar_concat(&mut self, args: &mut Siblings<'_>, offset: Offset) -> Result<Operation> {
        let program = self.definition.metavars.get_or_insert_with(Box::default);
        let first = macro_index(program.concat_parts.len(), offset)?;
        while let Some((_, token)) = args.peek() {
            let part = if token.is(self.source, Kind::Punctuation, "$") {
                let variable = self.metavar_variable(args, offset)?;
                self.definition.variables[variable as usize].used = true;
                self.add_drivers(variable);
                Part::Variable(variable)
            } else {
                args.next();
                let TreeKind::Leaf(kind @ (Kind::Identifier | Kind::String | Kind::RawString)) =
                    token.kind
                else {
                    return Err(error(
                        token.span.start,
                        "concat requires identifiers or string literals",
                    ));
                };
                let suffix = token
                    .lexed()
                    .ok_or_else(|| error(token.span.start, "expected a concat token"))?
                    .suffix_start;
                if suffix != token.span.end {
                    return Err(error(suffix, "concat string operands cannot have a suffix"));
                }
                Part::Token(LiteralToken {
                    span: token.span,
                    kind,
                })
            };
            self.definition
                .metavars
                .as_mut()
                .ok_or_else(|| error(offset, "missing concat operands"))?
                .concat_parts
                .push(part);
            if !args.eat(self.source, Kind::Punctuation, ",") {
                break;
            }
        }
        let program = self
            .definition
            .metavars
            .as_ref()
            .ok_or_else(|| error(offset, "missing concat operands"))?;
        let end = macro_index(program.concat_parts.len(), offset)?;
        if end - first < 2 {
            return Err(error(offset, "concat requires at least two operands"));
        }
        Ok(Operation::Concat { first, end })
    }
}
