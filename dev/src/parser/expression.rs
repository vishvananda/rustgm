use crate::lexer::{Kind, Lexed};
use crate::source::{Diagnostic, Offset, Span};
use crate::syntax::{
    ASSIGNMENT, BinaryOp, BinaryOperator, CAST, COMPARISON, LOGICAL_AND, LOGICAL_OR, NodeId, RANGE,
    Syntax, UnaryOp,
};
use crate::token_tree::Style;

use super::{FragmentKind, MacroEvent, MacroSite, Parser, Result};

#[derive(Clone, Copy)]
pub(super) enum Context {
    Value,
    BeforeBlock,
    Statement,
    Arm,
}

impl Context {
    pub(super) fn operand(self) -> Self {
        match self {
            Self::Statement | Self::Arm => Self::Value,
            other => other,
        }
    }
}

#[derive(Default)]
struct Condition {
    first_let: Option<Offset>,
    non_conjunction: bool,
}

impl Condition {
    fn error(offset: Offset) -> Diagnostic {
        Diagnostic {
            offset,
            message: "let is only permitted in a condition conjunction",
        }
    }

    fn exclude_let(&mut self) -> Result<()> {
        if let Some(offset) = self.first_let {
            return Err(Self::error(offset));
        }
        self.non_conjunction = true;
        Ok(())
    }
}

impl<const CRATE_MODE: bool, const CLASSIFIED: bool> Parser<'_, CRATE_MODE, CLASSIFIED> {
    pub(super) fn expression(&mut self) -> Result<NodeId> {
        self.expression_in(Context::Value)
    }

    pub(super) fn expression_in(&mut self, context: Context) -> Result<NodeId> {
        // The block parser attaches statement-position attributes.
        if !CRATE_MODE || matches!(context, Context::Statement) {
            return self.expr(ASSIGNMENT, context, None);
        }
        let owner = self.owner_start();
        let attrs = self.attributes(Style::Outer)?;
        let value = self.expr(ASSIGNMENT, context, None)?;
        self.attach(value, owner, attrs, None)
    }

    pub(super) fn condition(&mut self, context: Context) -> Result<NodeId> {
        self.expr(ASSIGNMENT, context, Some(&mut Condition::default()))
    }

    fn expr(
        &mut self,
        min: u8,
        context: Context,
        condition: Option<&mut Condition>,
    ) -> Result<NodeId> {
        self.nested(|parser| parser.expr_inner(min, context, condition))
    }

    fn expr_inner(
        &mut self,
        min: u8,
        context: Context,
        mut condition: Option<&mut Condition>,
    ) -> Result<NodeId> {
        let Some(lexed) = self.peek()? else {
            return Err(Diagnostic {
                offset: self.cursor.end,
                message: "expected expression",
            });
        };
        let start = lexed.token.span.start;
        let spelling = self.grammar_text(lexed);
        let mut left = if spelling == "let"
            && let Some(state) = condition.as_deref_mut()
        {
            if state.non_conjunction {
                return Err(Condition::error(start));
            }
            state.first_let.get_or_insert(start);
            self.take()?;
            let pattern = self.pattern(true, false)?;
            self.expect("=")?;
            // Prefix ranges can start a scrutinee. An infix range binds below
            // the scrutinee and is checked by the enclosing condition.
            let value = self.expr(LOGICAL_AND + 1, context, None)?;
            self.push(start, Syntax::LetCondition(pattern, value))
        } else if matches!(spelling, ".." | "..=") {
            let (range, open) = self.range(None, context, spelling == "..=")?;
            if let Some(state) = condition.as_deref_mut() {
                state.exclude_let()?;
            }
            if open {
                return Ok(range);
            }
            range
        } else {
            let (node, complete) = self.prefix(context, lexed, spelling)?;
            if complete {
                return Ok(node);
            }
            node
        };

        let mut nonassociative = 0;
        loop {
            let spelling = self.text()?;
            if spelling == "as" && min <= CAST {
                self.take()?;
                let (ty, ends_in_path) = self.type_no_bounds()?;
                match self.text()? {
                    "(" | "[" | "." | "?" => {
                        return Err(
                            self.error("cast followed by a postfix operator requires parentheses")?
                        );
                    }
                    // The crate type parser already consumes an angle list on
                    // a bare segment. A remaining operator follows a complete type.
                    "<" | "<<" if !CRATE_MODE && ends_in_path => {
                        return Err(self.error(
                            "cast followed by less-than or left shift requires parentheses",
                        )?);
                    }
                    _ => {}
                }
                left = self.push(start, Syntax::Cast(left, ty));
                continue;
            }

            if matches!(spelling, ".." | "..=") && min <= RANGE {
                if matches!(self.arena.node(left).kind, Syntax::Range(..)) {
                    return Err(self.error("comparison and range operators require parentheses")?);
                }
                let (range, open) = self.range(Some(left), context, spelling == "..=")?;
                if let Some(state) = condition.as_deref_mut() {
                    state.exclude_let()?;
                }
                if open {
                    return Ok(range);
                }
                left = range;
                continue;
            }

            let Some(op) = BinaryOp::parse(spelling) else {
                break;
            };
            let precedence = op.precedence();
            if precedence < min {
                break;
            }
            if precedence == nonassociative {
                return Err(self.error("comparison and range operators require parentheses")?);
            }
            if precedence == COMPARISON {
                nonassociative = precedence;
            } else {
                nonassociative = 0;
            }
            if let Some(state) = condition.as_deref_mut()
                && matches!(precedence, ASSIGNMENT | LOGICAL_OR)
            {
                state.exclude_let()?;
            }
            let in_chain = matches!(precedence, LOGICAL_AND | LOGICAL_OR);
            let operator = BinaryOperator {
                kind: op,
                start: self.take()?.start,
            };
            let right = self.expr(
                precedence + u8::from(precedence != ASSIGNMENT),
                context.operand(),
                if in_chain {
                    condition.as_deref_mut()
                } else {
                    None
                },
            )?;
            left = self.push(start, Syntax::Binary(operator, left, right));
        }
        Ok(left)
    }

    fn range(
        &mut self,
        from: Option<NodeId>,
        context: Context,
        inclusive: bool,
    ) -> Result<(NodeId, bool)> {
        let span = self.take()?;
        let to = if self.starts_expression(context)? {
            Some(self.expr(RANGE + 1, context.operand(), None)?)
        } else if inclusive {
            return Err(Diagnostic {
                offset: span.start,
                message: "inclusive range requires an end",
            });
        } else {
            None
        };
        let start = from.map_or(span.start, |left| self.span(left).start);
        Ok((
            self.push(start, Syntax::Range(inclusive, from, to)),
            to.is_none(),
        ))
    }

    pub(super) fn starts_expression(&mut self, context: Context) -> Result<bool> {
        let Some(lexed) = self.peek()? else {
            return Ok(false);
        };
        let token = lexed.token;
        let spelling = self.spelling(token.span);
        Ok(can_begin_expression(
            CRATE_MODE,
            matches!(context, Context::BeforeBlock),
            token.kind,
            spelling,
            self.spelling_view().keyword_edition(token.span),
        ) || (CRATE_MODE && spelling == "_"))
    }

    fn prefix(&mut self, context: Context, lexed: Lexed, spelling: &str) -> Result<(NodeId, bool)> {
        let start = lexed.token.span.start;
        let op = match spelling {
            "-" | "!" | "*" => {
                self.take()?;
                match spelling {
                    "-" => UnaryOp::Negate,
                    "!" => UnaryOp::Not,
                    _ => UnaryOp::Deref,
                }
            }
            "&" | "&&" => {
                self.eat_half("&", "&&")?;
                if self.eat("mut")? {
                    UnaryOp::BorrowMut
                } else if self.text()? == "raw" {
                    match self.next_text()? {
                        "const" => {
                            self.take()?;
                            self.take()?;
                            UnaryOp::RawConst
                        }
                        "mut" => {
                            self.take()?;
                            self.take()?;
                            UnaryOp::RawMut
                        }
                        _ => UnaryOp::Borrow,
                    }
                } else {
                    UnaryOp::Borrow
                }
            }
            _ => {
                let atom = self.atom(context, lexed, spelling)?;
                // A leading block or control expression completes a statement
                // or arm unless a dot or question mark continues it.
                if matches!(context, Context::Statement | Context::Arm)
                    && self.statement_boundary(atom, context)
                    && !matches!(self.text()?, "." | "?")
                {
                    return Ok((atom, true));
                }
                return Ok((self.postfix(atom)?, false));
            }
        };
        let value = self.expr(CAST + 1, context.operand(), None)?;
        Ok((self.push(start, Syntax::Unary(op, value)), false))
    }

    fn atom(&mut self, context: Context, lexed: Lexed, spelling: &str) -> Result<NodeId> {
        if let Some(kind) = self.opaque_kind()? {
            if kind == FragmentKind::Path {
                if self.next_text()? == "!" {
                    let path = self.simple_path()?;
                    self.take()?;
                    return self.macro_invocation(path, MacroSite::Expression);
                }
                // Only at the start of a statement can the parser continue a
                // forwarded path as a record constructor. In expression
                // position the captured fragment is already complete.
                if matches!(context, Context::Statement) && self.next_text()? == "{" {
                    let path = self.install_opaque_kind(FragmentKind::Expr, kind)?;
                    self.take()?;
                    return self.struct_expression(path);
                }
            }
            return self.install_opaque_kind(FragmentKind::Expr, kind);
        }
        if let Some(node) = self.literal_at(lexed)? {
            return Ok(node);
        }
        match spelling {
            "async" | "try" | "gen" if self.name(lexed.token) => self.path_expression(context),
            "gen" | "yield" if CRATE_MODE => self.body_atom(context),
            "static" if CRATE_MODE && self.starts_static_closure()? => self.body_atom(context),
            "_" if CRATE_MODE => {
                self.take()?;
                Ok(self.push(lexed.token.span.start, Syntax::Wildcard))
            }
            "(" => self.tuple_or_group(),
            "[" => self.array(),
            "{" | "if" | "loop" | "while" | "for" | "match" | "unsafe" | "const" | "async"
            | "try" | "move" | "|" | "||" | "break" | "return" | "continue" => {
                self.body_atom(context)
            }
            "::" => self.path_expression(context),
            "builtin" if CRATE_MODE && self.next_text()? == "#" => self.builtin_projection(false),
            "<" | "<<" | "<-" if CRATE_MODE => self.path_expression(context),
            _ => match lexed.token.kind {
                Kind::Identifier | Kind::RawIdentifier | Kind::CrateRoot => {
                    self.path_expression(context)
                }
                Kind::Lifetime | Kind::RawLifetime => self.label(),
                _ => Err(self.error("expected expression")?),
            },
        }
    }

    pub(super) fn builtin_projection(&mut self, field_type: bool) -> Result<NodeId> {
        let start = self.take()?.start;
        self.expect("#")?;
        let name = if field_type { "field_of" } else { "offset_of" };
        if !self.eat(name)? {
            let message = if field_type {
                "unsupported builtin type"
            } else {
                "unsupported builtin expression"
            };
            return Err(self.error(message)?);
        }
        self.expect("(")?;
        let owner = self.ty()?.0;
        self.expect(",")?;
        let path = self.expression()?;
        self.eat(",")?;
        self.expect(")")?;
        let kind = if field_type {
            Syntax::FieldRepresentation(owner, path)
        } else {
            Syntax::LayoutOffset(owner, path)
        };
        Ok(self.push(start, kind))
    }

    fn tuple_or_group(&mut self) -> Result<NodeId> {
        let start = self.take()?.start;
        let first = if self.text()? == ")" {
            None
        } else {
            Some(self.expression()?)
        };
        if let Some(child) = first
            && !self.eat(",")?
        {
            self.expect(")")?;
            return Ok(self.push(start, Syntax::Group(child)));
        }
        let children = self.comma_list(")", first, Self::expression)?;
        Ok(self.push(start, Syntax::Tuple(children)))
    }

    pub(super) fn array_count(&mut self) -> Result<NodeId> {
        if CRATE_MODE && self.text()? == "_" {
            let span = self.take()?;
            Ok(self.arena.push(span, Syntax::InferType))
        } else {
            self.expression()
        }
    }

    fn array(&mut self) -> Result<NodeId> {
        let start = self.take()?.start;
        let first = if self.text()? == "]" {
            None
        } else {
            Some(self.expression()?)
        };
        if let Some(value) = first {
            if self.eat(";")? {
                let count = self.array_count()?;
                self.expect("]")?;
                return Ok(self.push(start, Syntax::Repeat(value, count)));
            }
            if !self.eat(",")? {
                self.expect("]")?;
                let children = self.arena.list(&[value]);
                return Ok(self.push(start, Syntax::Array(children)));
            }
        }
        let children = self.comma_list("]", first, Self::expression)?;
        Ok(self.push(start, Syntax::Array(children)))
    }

    fn postfix(&mut self, mut value: NodeId) -> Result<NodeId> {
        let start = self.span(value).start;
        loop {
            let kind = match self.text()? {
                "(" => {
                    self.take()?;
                    Syntax::Call(value, self.arguments()?)
                }
                "[" => {
                    self.take()?;
                    let index = self.expression()?;
                    self.expect("]")?;
                    Syntax::Index(value, index)
                }
                "?" => {
                    self.take()?;
                    Syntax::Unary(UnaryOp::Try, value)
                }
                "." => {
                    self.take()?;
                    if self.text()? == "await"
                        && self.peek()?.is_some_and(|token| !self.name(token.token))
                    {
                        self.take()?;
                        Syntax::Unary(UnaryOp::Await, value)
                    } else {
                        value = self.projection(value)?;
                        continue;
                    }
                }
                _ => return Ok(value),
            };
            value = self.push(start, kind);
        }
    }

    fn arguments(&mut self) -> Result<crate::syntax::Children> {
        self.comma_list(")", None, Self::expression)
    }

    fn projection(&mut self, value: NodeId) -> Result<NodeId> {
        const MESSAGE: &str = "expected field name or canonical tuple index";
        let start = self.span(value).start;
        let Some(lexed) = self.peek()? else {
            return Err(self.error(MESSAGE)?);
        };
        let token = lexed.token;
        if self.name(token) {
            let name = self.take()?;
            if CRATE_MODE && self.eat("::")? {
                let method = self.push(name.start, Syntax::MethodName(name));
                let arguments_start = self.text()?;
                let method = self.apply_arguments(method, arguments_start)?;
                self.expect("(")?;
                let arguments = self.arguments()?;
                return Ok(self.push(start, Syntax::GenericMethodCall(value, method, arguments)));
            }
            let kind = if self.eat("(")? {
                Syntax::MethodCall(value, name, self.arguments()?)
            } else {
                Syntax::Field(value, name)
            };
            return Ok(self.push(start, kind));
        }
        if token.kind == Kind::Float
            && let Some((first, second)) = self.spelling(token.span).split_once('.')
            && canonical_index(first)
        {
            let end = token.span.start
                + Offset::try_from(first.len()).map_err(|_| Diagnostic {
                    offset: token.span.start,
                    message: "tuple index exceeds the source offset limit",
                })?;
            let first = Span {
                start: token.span.start,
                end,
            };
            let field = self
                .arena
                .push(Span { start, end }, Syntax::Field(value, first));
            if second.is_empty() {
                self.cursor.keep_punctuation(Span {
                    start: end,
                    end: token.span.end,
                });
                return Ok(field);
            }
            if !canonical_index(second) {
                return Err(Diagnostic {
                    offset: end + 1,
                    message: MESSAGE,
                });
            }
            self.take()?;
            let second = Span {
                start: end + 1,
                end: token.span.end,
            };
            return Ok(self.push(start, Syntax::Field(field, second)));
        }
        if token.kind == Kind::Integer && canonical_index(self.spelling(token.span)) {
            let index = self.take()?;
            if CRATE_MODE && self.text()? == "::" {
                return Err(Diagnostic {
                    offset: index.start,
                    message: "generic method requires an identifier",
                });
            }
            return Ok(self.push(start, Syntax::Field(value, index)));
        }
        Err(self.error(MESSAGE)?)
    }

    fn path_expression(&mut self, context: Context) -> Result<NodeId> {
        let path = self.path()?;
        if self.eat("!")? {
            return self.macro_invocation(path, MacroSite::Expression);
        }
        if !matches!(context, Context::BeforeBlock) && self.eat("{")? {
            return self.struct_expression(path);
        }
        Ok(path)
    }

    pub(super) fn macro_invocation(&mut self, path: NodeId, site: MacroSite) -> Result<NodeId> {
        let capture = self.macro_capture()?;
        let node = self.push(self.span(path).start, Syntax::Macro(path, capture));
        self.macro_event(MacroEvent::Invocation(node, site));
        Ok(node)
    }

    pub(super) fn macro_capture(&mut self) -> Result<u32> {
        if !matches!(self.text()?, "(" | "[" | "{") {
            return Err(self.error("expected macro delimiter")?);
        }
        let spelling = self.spelling_view();
        let trees = self.arena.forest.capture(spelling, || self.cursor.take())?;
        let id = self.table_index(self.arena.captures.len())?;
        self.arena.captures.push(trees);
        Ok(id)
    }

    fn struct_expression(&mut self, path: NodeId) -> Result<NodeId> {
        let mark = self.scratch.len();
        let mut base = None;
        while self.text()? != "}" {
            if self.text()? == ".." {
                let span = self.take()?;
                if CRATE_MODE && self.text()? == "}" {
                    base = Some(self.arena.push(span, Syntax::RestPattern));
                    break;
                }
                base = Some(self.expression()?);
                if self.eat(",")? && self.text()? == "}" {
                    return Err(Diagnostic {
                        offset: self.cursor.end - 1,
                        message: "unexpected comma after struct update base",
                    });
                }
                break;
            }
            let owner = self.owner_start();
            let attrs = self.attributes(Style::Outer)?;
            let field = self.struct_field()?;
            let field = self.attach(field, owner, attrs, None)?;
            self.scratch.push(field);
            if !self.eat(",")? {
                break;
            }
        }
        self.expect("}")?;
        let fields = self.list(mark);
        Ok(self.push(self.span(path).start, Syntax::Struct(path, fields, base)))
    }

    fn struct_field(&mut self) -> Result<NodeId> {
        let Some(lexed) = self.peek()? else {
            return Err(self.error("expected struct field")?);
        };
        let token = lexed.token;
        let numeric = token.kind == Kind::Integer && canonical_index(self.spelling(token.span));
        if !numeric && !self.name(token) {
            return Err(self.error("expected struct field")?);
        }
        let name = self.take()?;
        let value = if self.eat(":")? {
            self.expression()?
        } else if numeric {
            return Err(Diagnostic {
                offset: name.start,
                message: "numeric struct field requires a value",
            });
        } else {
            self.arena.push(name, Syntax::Name)
        };
        Ok(self.push(name.start, Syntax::FieldInit(name, value)))
    }
}

pub(super) fn canonical_index(s: &str) -> bool {
    !s.is_empty() && (s.len() == 1 || !s.starts_with('0')) && s.bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn can_begin_expression(
    crate_mode: bool,
    before_block: bool,
    kind: Kind,
    spelling: &str,
    edition: crate::edition::Edition,
) -> bool {
    match kind {
        Kind::Punctuation => match spelling {
            "{" => !before_block,
            "<" | "<<" | "<-" | "#" => crate_mode,
            "(" | "[" | "::" | "-" | "!" | "*" | "&" | "&&" | "|" | "||" | ".." | "..=" => true,
            _ => false,
        },
        Kind::Identifier => {
            crate::identifier::name_in(kind, spelling, edition).is_some()
                || matches!(
                    spelling,
                    "true"
                        | "false"
                        | "self"
                        | "Self"
                        | "super"
                        | "crate"
                        | "if"
                        | "match"
                        | "loop"
                        | "for"
                        | "while"
                        | "return"
                        | "break"
                        | "continue"
                        | "unsafe"
                        | "const"
                        | "try"
                        | "async"
                        | "move"
                )
                || crate_mode && matches!(spelling, "gen" | "yield" | "static")
        }
        Kind::RawIdentifier
        | Kind::CrateRoot
        | Kind::OpaqueFragment
        | Kind::Lifetime
        | Kind::RawLifetime
        | Kind::Integer
        | Kind::Float
        | Kind::Character
        | Kind::Byte
        | Kind::String
        | Kind::ByteString
        | Kind::CString
        | Kind::RawString
        | Kind::RawByteString
        | Kind::RawCString => true,
        _ => false,
    }
}
