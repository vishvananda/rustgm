//! Statement boundaries and control expressions share the ordinary cursor.
use super::{
    BlockFlavor, CONDITION, Context, Kind, LexError, NORMAL, NodeId, P, Parser, Span, TokenKind,
    Word, error,
};

use super::fragment::FragmentKind as F;

#[derive(Clone, Copy, Default)]
pub(super) struct ClosureModifiers {
    pub(super) moving: bool,
    pub(super) asynchronous: bool,
    pub(super) immovable: bool,
}

impl Parser<'_, '_> {
    pub(super) fn closure_modifier_after(&mut self) -> Result<bool, LexError> {
        Ok(self.cursor.peek_word(1)? == Word::Move
            || self
                .cursor
                .peek(1)?
                .is_some_and(|token| matches!(token.kind, TokenKind::Punctuation(P::Or | P::OrOr))))
    }
    pub(super) fn const_expression(&mut self) -> Result<NodeId, LexError> {
        let token = self.required()?;
        if !self.cursor.at_word(Word::Move)?
            && !self.cursor.at(P::Or)?
            && !self.cursor.at(P::OrOr)?
        {
            let block = self.block(BlockFlavor::Const)?;
            self.ast.nodes[block.get() as usize].span.start = token.start;
            return Ok(block);
        }
        let start = self.cursor.peek(0)?.map_or(token.end, |next| next.start);
        let moving = self.eat_word(Word::Move)?;
        let closure = self.closure(
            start,
            ClosureModifiers {
                moving,
                ..ClosureModifiers::default()
            },
        )?;
        let gate = self.ast.next_expression_gate()?;
        let node = self.node(token.start, Kind::ConstClosure { closure, gate })?;
        self.ast.record_expression_gate(
            node,
            Span {
                start: token.start,
                end: token.end,
            },
        )?;
        Ok(node)
    }
    pub(super) fn try_block(&mut self) -> Result<NodeId, LexError> {
        let token = self.required()?;
        let body = self.block(BlockFlavor::Plain)?;
        let gate = self.ast.next_expression_gate()?;
        let node = self.node(token.start, Kind::TryBlock { body, gate })?;
        self.ast.record_expression_gate(
            node,
            Span {
                start: token.start,
                end: token.end,
            },
        )?;
        Ok(node)
    }
    pub(super) fn block(&mut self, flavor: BlockFlavor) -> Result<NodeId, LexError> {
        if let Some(node) = self.interpolated(&[F::Block])? {
            return Ok(node);
        }
        let start = self.expect(P::OpenBrace)?.start;
        let inner = if self.extended {
            self.attributes(true)?
        } else {
            crate::syntax::item::AttributeRange::default()
        };
        let (statements, tail) = self.statement_list(Some(P::CloseBrace))?;
        let block = self.node(
            start,
            Kind::Block {
                flavor,
                statements,
                tail,
            },
        )?;
        self.record_tail(block, tail);
        self.attach(inner, block)
    }
    /// A tail with attributes may be configured out after parsing.
    pub(super) fn record_tail(&mut self, node: NodeId, tail: Option<NodeId>) {
        if tail.is_some_and(|tail| matches!(self.ast.node(tail).kind, Kind::Attributed { .. })) {
            self.ast.pending.tails.push(node);
        }
    }

    // Forced only without debug assertions: debug builds keep the call so
    // recursive-descent frames stay small enough for the nesting limit.
    #[cfg_attr(not(debug_assertions), inline(always))]
    #[cfg_attr(
        not(debug_assertions),
        expect(
            clippy::inline_always,
            reason = "per-statement boundary probe; callgrind shows calls dominate"
        )
    )]
    fn end_statements(&mut self, close: Option<P>) -> Result<bool, LexError> {
        if let Some(close) = close {
            self.eat(close)
        } else {
            Ok(self.cursor.peek(0)?.is_none())
        }
    }
    pub(super) fn statement_list(
        &mut self,
        close: Option<P>,
    ) -> Result<(super::List, Option<NodeId>), LexError> {
        let mark = self.scratch.len();
        let mut tail = None;
        while !self.end_statements(close)? {
            let attrs = if self.extended {
                self.attributes(false)?
            } else {
                crate::syntax::item::AttributeRange::default()
            };
            let statement = if let Some(statement) = self.interpolated(&[F::Statement])? {
                // As in rustc, an interpolated expression statement stays
                // without a semicolon: a written `;` after it is an empty
                // statement, so its `()` requirement remains.
                if !self.eat(P::Semicolon)?
                    && let Kind::Statement { value, .. } = self.ast.node(statement).kind
                    && self.end_statements(close)?
                {
                    tail = Some(self.attach(attrs, value)?);
                    break;
                }
                statement
            } else if self.extended && self.starts_item()? {
                self.item_in(super::items::Scope::Module)?
            } else if self.cursor.at(P::Semicolon)? {
                let token = self.required()?;
                self.node(token.start, Kind::EmptyStatement)?
            } else if self.starts_let_statement()? {
                self.let_statement(true)?
            } else {
                // Opaque Expr inputs keep their already established category,
                // even when their imported root happens to be a macro call.
                let opaque = self
                    .cursor
                    .peek(0)?
                    .is_some_and(|token| matches!(token.kind, TokenKind::Interpolated(_)));
                let value = self.expr(
                    0,
                    Context {
                        statement: true,
                        ..NORMAL
                    },
                )?;
                if self.eat(P::Semicolon)? {
                    if !opaque {
                        self.statement_macro(value);
                    }
                    self.node(
                        self.ast.node(value).span.start,
                        Kind::Statement {
                            value,
                            semicolon: true,
                        },
                    )?
                } else if self.end_statements(close)? {
                    if !opaque && close.is_none() {
                        // A statement expansion keeps its raw final invocation
                        // in statement grammar, even without a written `;`.
                        self.statement_macro(value);
                    } else if !opaque {
                        self.statement_tail_macro(value);
                    }
                    tail = Some(self.attach(attrs, value)?);
                    break;
                } else if self.with_block(value) {
                    self.node(
                        self.ast.node(value).span.start,
                        Kind::Statement {
                            value,
                            semicolon: false,
                        },
                    )?
                } else {
                    return Err(self.error("expected semicolon or end of block")?);
                }
            };
            let statement = self.attach(attrs, statement)?;
            self.scratch.push(statement);
        }
        let statements = self.list(mark)?;
        Ok((statements, tail))
    }
    pub(super) fn starts_let_statement(&mut self) -> Result<bool, LexError> {
        Ok(self.cursor.at_word(Word::Let)?
            || self.cursor.at_word(Word::Super)? && self.cursor.peek_word(1)? == Word::Let)
    }

    pub(super) fn let_statement(&mut self, semicolon: bool) -> Result<NodeId, LexError> {
        let super_ = self.cursor.at_word(Word::Super)?;
        let start = self.required()?.start;
        if super_ && !self.eat_word(Word::Let)? {
            return Err(self.error("expected let after super")?);
        }
        let pattern = self.pattern(false)?;
        let ty = if self.eat(P::Colon)? {
            Some(self.ty()?)
        } else {
            None
        };
        let value = if self.eat(P::Equal)? {
            Some(self.expr(0, NORMAL)?)
        } else {
            None
        };
        let brace_ending = self.cursor.last_kind() == Some(TokenKind::Punctuation(P::CloseBrace));
        let otherwise = if self.eat_word(Word::Else)? {
            let Some(value) = value else {
                return Err(error(start, "let else requires an initializer"));
            };
            if brace_ending {
                return Err(error(
                    start,
                    "let else initializer ending in a brace requires parentheses",
                ));
            }
            if matches!(
                self.ast.node(value).kind,
                Kind::Binary {
                    op: P::AndAnd | P::OrOr,
                    ..
                }
            ) {
                return Err(error(
                    start,
                    "let else lazy boolean initializer requires parentheses",
                ));
            }
            Some(self.block(BlockFlavor::Plain)?)
        } else {
            None
        };
        if semicolon {
            self.expect(P::Semicolon)?;
        }
        self.node(
            start,
            Kind::Let {
                pattern,
                ty,
                value,
                otherwise,
                super_,
            },
        )
    }

    pub(super) fn let_condition(&mut self, context: Context) -> Result<NodeId, LexError> {
        let start = self.required()?.start;
        let pattern = self.pattern(true)?;
        self.expect(P::Equal)?;
        let value = self.expr(
            41,
            Context {
                condition: false,
                ..context
            },
        )?;
        self.node(start, Kind::LetCondition { pattern, value })
    }

    pub(super) fn if_expression(&mut self) -> Result<NodeId, LexError> {
        let start = self.required()?.start;
        let condition = self.expr(0, CONDITION)?;
        self.validate_condition(condition)?;
        let then = self.block(BlockFlavor::Plain)?;
        let otherwise = if self.eat_word(Word::Else)? {
            Some(if self.cursor.at_word(Word::If)? {
                // The Pratt parser attaches postfix operators to the entire
                // conditional after the last else arm has been parsed.
                self.enter_expression()?;
                let branch = self.if_expression();
                self.depth -= 1;
                branch?
            } else {
                self.block(BlockFlavor::Plain)?
            })
        } else {
            None
        };
        self.node(
            start,
            Kind::If {
                condition,
                then,
                otherwise,
            },
        )
    }

    fn validate_condition(&mut self, root: NodeId) -> Result<(), LexError> {
        // A condition's top-level conjunction may contain let expressions. A let
        // under ||, parentheses or another operator is not a let-chain operand.
        self.condition_work.clear();
        self.condition_work.push((root, true));
        let mut has_let = false;
        let mut excluded = None;
        while let Some((id, allowed)) = self.condition_work.pop() {
            let node = self.ast.node(id);
            match node.kind {
                Kind::LetCondition { .. } => {
                    has_let = true;
                    if !allowed {
                        return Err(error(
                            node.span.start,
                            "let is only permitted in a condition conjunction",
                        ));
                    }
                }
                Kind::Binary { op, left, right } => {
                    let child_allowed = allowed && op == P::AndAnd;
                    if allowed
                        && (op == P::OrOr
                            || super::precedence(op).is_some_and(|(power, _)| power == 10))
                    {
                        excluded = Some(node.span.start);
                    }
                    self.condition_work.push((left, child_allowed));
                    self.condition_work.push((right, child_allowed));
                }
                Kind::Range { start, end, .. } => {
                    if allowed {
                        excluded = Some(node.span.start);
                    }
                    for child in [start, end].into_iter().flatten() {
                        self.condition_work.push((child, false));
                    }
                }
                _ => {}
            }
        }
        if has_let && let Some(offset) = excluded {
            return Err(error(offset, "let-chain operand requires parentheses"));
        }
        Ok(())
    }

    pub(super) fn loop_expression(&mut self) -> Result<NodeId, LexError> {
        let token = self.required()?;
        let kind = match self.cursor.last_word() {
            Word::Loop => Kind::Loop {
                body: self.block(BlockFlavor::Plain)?,
            },
            Word::While => {
                let condition = self.expr(0, CONDITION)?;
                self.validate_condition(condition)?;
                Kind::While {
                    condition,
                    body: self.block(BlockFlavor::Plain)?,
                }
            }
            _ => {
                let pattern = self.pattern(true)?;
                if !self.eat_word(Word::In)? {
                    return Err(self.error("for requires in")?);
                }
                let iterator = self.expr(
                    0,
                    Context {
                        condition: false,
                        ..CONDITION
                    },
                )?;
                Kind::For {
                    pattern,
                    iterator,
                    body: self.block(BlockFlavor::Plain)?,
                }
            }
        };
        self.node(token.start, kind)
    }

    pub(super) fn labeled(&mut self) -> Result<NodeId, LexError> {
        let token = self.required()?;
        self.expect(P::Colon)?;
        let value = if self.cursor.at(P::OpenBrace)? {
            self.block(BlockFlavor::Plain)?
        } else if self.cursor.at_word(Word::Loop)?
            || self.cursor.at_word(Word::While)?
            || self.cursor.at_word(Word::For)?
        {
            self.loop_expression()?
        } else {
            return Err(self.error("label requires a loop or block")?);
        };
        self.node(
            token.start,
            Kind::Label {
                name: Span {
                    start: token.start,
                    end: token.end,
                },
                value,
            },
        )
    }

    fn optional_label(&mut self) -> Result<Option<Span>, LexError> {
        if self
            .cursor
            .peek(0)?
            .is_some_and(|t| matches!(t.kind, TokenKind::Lifetime | TokenKind::RawLifetime))
        {
            let token = self.required()?;
            Ok(Some(Span {
                start: token.start,
                end: token.end,
            }))
        } else {
            Ok(None)
        }
    }

    pub(super) fn jump(&mut self) -> Result<NodeId, LexError> {
        let token = self.required()?;
        let kind = match self.cursor.last_word() {
            Word::Continue => Kind::Continue(self.optional_label()?),
            Word::Break => {
                let label = self.optional_label()?;
                let value = if self.can_start()? {
                    Some(self.expr(0, NORMAL)?)
                } else {
                    None
                };
                Kind::Break { label, value }
            }
            word => {
                let value = if self.can_start()? {
                    Some(self.expr(0, NORMAL)?)
                } else {
                    None
                };
                if word == Word::Yield {
                    Kind::Yield(value)
                } else {
                    Kind::Return(value)
                }
            }
        };
        self.node(token.start, kind)
    }

    pub(super) fn match_expression(&mut self) -> Result<NodeId, LexError> {
        let start = self.required()?.start;
        let value = self.expr(
            0,
            Context {
                condition: false,
                ..CONDITION
            },
        )?;
        self.expect(P::OpenBrace)?;
        // Inner attributes open the arm list as they open a block.
        let inner = if self.extended {
            self.attributes(true)?
        } else {
            crate::syntax::item::AttributeRange::default()
        };
        let mark = self.scratch.len();
        while !self.eat(P::CloseBrace)? {
            let attributes = if self.extended {
                self.attributes(false)?
            } else {
                crate::syntax::item::AttributeRange::default()
            };
            let pattern = self.pattern(true)?;
            let guard = if self.eat_word(Word::If)? {
                // The fat arrow, unlike an if/while body, leaves struct literals unambiguous.
                let guard = self.expr(
                    0,
                    Context {
                        condition: true,
                        ..NORMAL
                    },
                )?;
                self.validate_condition(guard)?;
                Some(guard)
            } else {
                None
            };
            self.expect(P::FatArrow)?;
            let value = self.expr(
                0,
                Context {
                    statement: true,
                    ..NORMAL
                },
            )?;
            let arm = self.node(
                self.ast.node(pattern).span.start,
                Kind::Arm {
                    pattern,
                    guard,
                    value,
                },
            )?;
            let arm = self.attach(attributes, arm)?;
            self.scratch.push(arm);
            if self.eat(P::CloseBrace)? {
                break;
            }
            if !self.eat(P::Comma)? && !self.with_block(value) {
                return Err(self.error("expected comma after match arm")?);
            }
        }
        let arms = self.list(mark)?;
        let node = self.node(start, Kind::Match { value, arms })?;
        self.attach(inner, node)
    }

    pub(super) fn closure(
        &mut self,
        start: u32,
        modifiers: ClosureModifiers,
    ) -> Result<NodeId, LexError> {
        let mark = self.scratch.len();
        if !self.eat(P::OrOr)? {
            self.expect(P::Or)?;
            while !self.eat(P::Or)? {
                let attributes = if self.extended {
                    self.attributes(false)?
                } else {
                    crate::syntax::item::AttributeRange::default()
                };
                let pattern = self.pattern(false)?;
                let ty = if self.eat(P::Colon)? {
                    Some(self.ty()?)
                } else {
                    None
                };
                let parameter = self.node(
                    self.ast.node(pattern).span.start,
                    Kind::Parameter {
                        pattern,
                        ty,
                        anonymous: false,
                    },
                )?;
                let parameter = self.attach(attributes, parameter)?;
                self.scratch.push(parameter);
                if self.eat(P::Or)? {
                    break;
                }
                self.expect(P::Comma)?;
            }
        }
        let parameters = self.list(mark)?;
        let result = if self.eat(P::Arrow)? {
            Some(self.ty()?)
        } else {
            None
        };
        let body = if result.is_some() {
            self.block(BlockFlavor::Plain)?
        } else {
            self.expr(0, NORMAL)?
        };
        self.node(
            start,
            Kind::Closure {
                parameters,
                result,
                body,
                moving: modifiers.moving,
                asynchronous: modifiers.asynchronous,
                immovable: modifiers.immovable,
            },
        )
    }

    pub(super) fn deferred_expression(&mut self) -> Result<NodeId, LexError> {
        let start = self.required()?.start;
        let asynchronous = self.cursor.last_word() == Word::Async;
        let moving = self.eat_word(Word::Move)?;
        if asynchronous && !self.cursor.at(P::OpenBrace)? {
            return self.closure(
                start,
                ClosureModifiers {
                    moving,
                    asynchronous,
                    ..ClosureModifiers::default()
                },
            );
        }
        let flavor = match (asynchronous, moving) {
            (true, false) => BlockFlavor::Async,
            (true, true) => BlockFlavor::AsyncMove,
            (false, false) => BlockFlavor::Gen,
            (false, true) => BlockFlavor::GenMove,
        };
        let block = self.block(flavor)?;
        self.ast.nodes[block.get() as usize].span.start = start;
        Ok(block)
    }

    pub(super) fn block_after_optional_move(&mut self) -> Result<bool, LexError> {
        let offset = 1 + usize::from(self.cursor.peek_word(1)? == Word::Move);
        Ok(self
            .cursor
            .peek(offset)?
            .is_some_and(|token| token.kind == TokenKind::Punctuation(P::OpenBrace)))
    }

    pub(super) fn static_closure(&mut self) -> Result<NodeId, LexError> {
        let start = self.required()?.start;
        let moving = self.eat_word(Word::Move)?;
        self.closure(
            start,
            ClosureModifiers {
                moving,
                immovable: true,
                ..ClosureModifiers::default()
            },
        )
    }
}
