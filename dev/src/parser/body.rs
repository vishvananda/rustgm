use crate::identifier;
use crate::lexer::Kind;
use crate::source::{Diagnostic, Offset, Span};
use crate::syntax::{BinaryOp, BlockFlavor, Children, NodeId, Syntax};
use crate::token_tree::{Delimiter, Style, TreeKind};

use super::items::Owner;

use super::expression::Context;
use super::{MacroEvent, MacroSite, Parser, Result};

impl<const CRATE_MODE: bool, const CLASSIFIED: bool> Parser<'_, CRATE_MODE, CLASSIFIED> {
    pub(super) fn statement_boundary(&self, mut node: NodeId, context: Context) -> bool {
        while let Syntax::Attributed(_, _, inner) = self.arena.node(node).kind {
            node = inner;
        }
        match self.arena.node(node).kind {
            Syntax::Block(flavor, ..) if flavor.is_resumable() => false,
            Syntax::Block(..)
            | Syntax::TryBlock(_)
            | Syntax::If(..)
            | Syntax::Loop(_)
            | Syntax::While(..)
            | Syntax::For(..)
            | Syntax::Match(..)
            | Syntax::Label(..) => true,
            Syntax::Macro(_, capture) if matches!(context, Context::Statement) => {
                let trees = &self.arena.captures[capture as usize];
                matches!(
                    self.arena.forest.nodes[trees.start as usize].kind,
                    TreeKind::Group(Delimiter::Brace)
                )
            }
            _ => false,
        }
    }

    pub(super) fn body_atom(&mut self, context: Context) -> Result<NodeId> {
        let start = self.offset()?;
        match self.text()? {
            "{" => self.plain_block(),
            "if" => self.if_expression(),
            "|" | "||" => self.closure(start, (false, false, false), context),
            "loop" => {
                self.take()?;
                let block = self.plain_block()?;
                Ok(self.push(start, Syntax::Loop(block)))
            }
            "while" => {
                self.take()?;
                let condition = self.condition(Context::BeforeBlock)?;
                let block = self.plain_block()?;
                Ok(self.push(start, Syntax::While(condition, block)))
            }
            "for" => {
                self.take()?;
                let pattern = self.pattern(true, false)?;
                if !self.eat("in")? {
                    return Err(self.error("for requires in")?);
                }
                let iterator = self.expression_in(Context::BeforeBlock)?;
                let block = self.plain_block()?;
                Ok(self.push(start, Syntax::For(pattern, iterator, block)))
            }
            "match" => self.match_expression(),
            "unsafe" => {
                self.take()?;
                self.block(start, BlockFlavor::Unsafe)
            }
            "try" => {
                self.take()?;
                let block = self.plain_block()?;
                Ok(self.push(start, Syntax::TryBlock(block)))
            }
            "const" => {
                self.take()?;
                if self.text()? == "{" || self.opaque_kind()? == Some(super::FragmentKind::Block) {
                    self.block(start, BlockFlavor::Const)
                } else {
                    let closure_start = self.offset()?;
                    let moving = self.eat("move")?;
                    let closure = self.closure(closure_start, (moving, false, false), context)?;
                    Ok(self.push(start, Syntax::ConstClosure(closure)))
                }
            }
            "async" => {
                self.take()?;
                let moving = self.eat("move")?;
                if matches!(self.text()?, "|" | "||") {
                    self.closure(start, (moving, true, false), context)
                } else {
                    let flavor = if moving {
                        BlockFlavor::AsyncMove
                    } else {
                        BlockFlavor::Async
                    };
                    self.block(start, flavor)
                }
            }
            "gen" => {
                self.take()?;
                let flavor = if self.eat("move")? {
                    BlockFlavor::GenMove
                } else {
                    BlockFlavor::Gen
                };
                self.block(start, flavor)
            }
            "static" => {
                self.take()?;
                let moving = self.eat("move")?;
                self.closure(start, (moving, false, true), context)
            }
            "move" => {
                self.take()?;
                self.closure(start, (true, false, false), context)
            }
            "break" => {
                self.take()?;
                let label = self.lifetime(false)?;
                let value = self.optional_expression(context)?;
                Ok(self.push(start, Syntax::Break(label, value)))
            }
            "return" => {
                self.take()?;
                let value = self.optional_expression(Context::Value)?;
                Ok(self.push(start, Syntax::Return(value)))
            }
            "yield" => {
                self.take()?;
                let value = self.optional_expression(context)?;
                Ok(self.push(start, Syntax::Yield(value)))
            }
            "continue" => {
                self.take()?;
                let label = self.lifetime(false)?;
                Ok(self.push(start, Syntax::Continue(label)))
            }
            _ => unreachable!(),
        }
    }

    fn optional_expression(&mut self, start_context: Context) -> Result<Option<NodeId>> {
        // In a brace-delimited head, a bare `{` after `break` starts the
        // enclosing body. A value that does start here owns its expression.
        if self.starts_expression(start_context)? {
            Ok(Some(self.expression()?))
        } else {
            Ok(None)
        }
    }

    pub(super) fn lifetime(&mut self, in_type: bool) -> Result<Option<Span>> {
        if let Some(lexed) = self.peek()?
            && matches!(lexed.token.kind, Kind::Lifetime | Kind::RawLifetime)
        {
            let token = lexed.token;
            if !identifier::is_lifetime(
                token.kind,
                self.spelling(token.span),
                in_type,
                self.spelling_view().keyword_edition(token.span),
            ) {
                return Err(self.error(if in_type {
                    "invalid lifetime"
                } else {
                    "invalid label"
                })?);
            }
            return Ok(Some(self.take()?));
        }
        Ok(None)
    }

    pub(super) fn label(&mut self) -> Result<NodeId> {
        let name = self.lifetime(false)?.ok_or(Diagnostic {
            offset: self.cursor.end,
            message: "expected a label",
        })?;
        self.expect(":")?;
        if !matches!(self.text()?, "{" | "loop" | "while" | "for") {
            return Err(self.error("label requires a loop or block")?);
        }
        let value = self.body_atom(Context::Value)?;
        Ok(self.push(name.start, Syntax::Label(name, value)))
    }

    pub(super) fn plain_block(&mut self) -> Result<NodeId> {
        if let Some(block) = self.install_opaque(super::FragmentKind::Block)? {
            return Ok(block);
        }
        let start = self.offset()?;
        self.block(start, BlockFlavor::Plain)
    }

    pub(super) fn block(&mut self, start: Offset, flavor: BlockFlavor) -> Result<NodeId> {
        if let Some(kind @ super::FragmentKind::Block) = self.opaque_kind()? {
            let block = self.install_opaque_kind(kind, kind)?;
            let Syntax::Block(BlockFlavor::Plain, statements, tail) = self.arena.node(block).kind
            else {
                unreachable!("a block fragment is a plain block");
            };
            self.arena
                .set_kind(block, Syntax::Block(flavor, statements, tail));
            self.arena.set_start(block, start);
            return Ok(block);
        }
        let block_start = self.owner_start();
        self.expect("{")?;
        let inner = self.attributes(Style::Inner)?;
        self.macro_event(MacroEvent::EnterScope);
        let (statements, tail) = self.block_contents("}", false)?;
        self.expect("}")?;
        self.macro_event(MacroEvent::ExitScope);
        let block = self.push(start, Syntax::Block(flavor, statements, tail));
        self.attach(block, block_start, inner, Some(start))
    }

    fn block_contents(
        &mut self,
        close: &str,
        expansion: bool,
    ) -> Result<(Children, Option<NodeId>)> {
        let mark = self.scratch.len();
        let mut tail = None;
        while self.text()? != close {
            let owner = self.owner_start();
            let attrs = self.attributes(Style::Outer)?;
            let spelling = self.text()?;
            // A path can be the head of a new macro invocation. Unlike
            // a captured expression, the invocation belongs to this
            // block and can expand to statements.
            let opaque = CLASSIFIED
                && self
                    .opaque_kind()?
                    .is_some_and(|kind| kind != super::FragmentKind::Path);
            let statement = match spelling {
                ";" => {
                    let span = self.take()?;
                    self.arena.push(span, Syntax::EmptyStatement)
                }
                "let" => self.let_statement(true, false)?,
                "super" if self.next_text()? == "let" => self.let_statement(true, true)?,
                _ if CLASSIFIED && self.opaque_kind()? == Some(super::FragmentKind::Stmt) => {
                    let stmt = self.install_opaque_kind(
                        super::FragmentKind::Stmt,
                        super::FragmentKind::Stmt,
                    )?;
                    if !expansion
                        && self.text()? == close
                        && let Syntax::Statement(expr, false) = self.arena.node(stmt).kind
                    {
                        let attributed = self.attach(expr, owner, attrs, None)?;
                        if attributed != expr
                            && let Some(closing) = self.peek()?
                        {
                            self.arena.set_end(attributed, closing.token.span.end);
                        }
                        tail = Some(attributed);
                        break;
                    }
                    stmt
                }
                _ if self.starts_item(spelling)? => {
                    let item = self.attributed_item(Owner::Free, owner, attrs)?;
                    self.scratch.push(item);
                    continue;
                }
                _ => {
                    let expr = self.expression_in(Context::Statement)?;
                    let semicolon = self.eat(";")?;
                    if !opaque {
                        self.statement_macro(expr, semicolon);
                    }
                    if !semicolon && self.text()? == close {
                        if expansion
                            && !opaque
                            && let Some(MacroEvent::Invocation(call, site)) = self
                                .macro_events
                                .as_mut()
                                .and_then(|events| events.last_mut())
                            && *call == expr
                        {
                            *site = MacroSite::Statements;
                        }
                        let attributed = self.attach(expr, owner, attrs, None)?;
                        if attributed != expr
                            && let Some(closing) = self.peek()?
                        {
                            self.arena.set_end(attributed, closing.token.span.end);
                        }
                        tail = Some(attributed);
                        break;
                    }
                    if !semicolon && !self.statement_boundary(expr, Context::Statement) {
                        return Err(self.error("expected semicolon or end of block")?);
                    }
                    self.push(self.span(expr).start, Syntax::Statement(expr, semicolon))
                }
            };
            let statement = self.attach(statement, owner, attrs, None)?;
            self.scratch.push(statement);
        }
        Ok((self.list(mark), tail))
    }

    pub(super) fn expanded_statements(&mut self, start: Offset) -> Result<NodeId> {
        let (statements, tail) = self.block_contents("", true)?;
        Ok(self.push(start, Syntax::Expansion(statements, tail)))
    }

    pub(super) fn let_statement(&mut self, semicolon: bool, super_let: bool) -> Result<NodeId> {
        let start = self.take()?.start;
        if super_let {
            self.expect("let")?;
            self.arena.has_super_let = true;
        }
        let pattern = self.pattern(false, false)?;
        let ty = if self.eat(":")? {
            Some(self.ty()?.0)
        } else {
            None
        };
        let value = if self.eat("=")? {
            Some(self.expression()?)
        } else {
            None
        };
        let otherwise = if self.eat("else")? {
            let Some(value) = value else {
                return Err(Diagnostic {
                    offset: start,
                    message: "let else requires an initializer",
                });
            };
            if let Syntax::Binary(op, ..) = self.arena.node(value).kind
                && matches!(op.kind, BinaryOp::And | BinaryOp::Or)
            {
                return Err(Diagnostic {
                    offset: start,
                    message: "let else lazy boolean initializer requires parentheses",
                });
            }
            let end = self.span(value).end;
            if self.spelling_view().byte(end - 1) == b'}' {
                return Err(Diagnostic {
                    offset: start,
                    message: "let else initializer ending in a brace requires parentheses",
                });
            }
            Some(self.plain_block()?)
        } else {
            None
        };
        if semicolon {
            self.expect(";")?;
        }
        Ok(self.push(
            start,
            Syntax::Let {
                super_let,
                pattern,
                ty,
                value,
                otherwise,
            },
        ))
    }

    fn if_expression(&mut self) -> Result<NodeId> {
        let start = self.take()?.start;
        let condition = self.condition(Context::BeforeBlock)?;
        let yes = self.plain_block()?;
        let no = if self.eat("else")? {
            Some(if self.text()? == "if" {
                self.nested(Self::if_expression)?
            } else {
                self.plain_block()?
            })
        } else {
            None
        };
        Ok(self.push(start, Syntax::If(condition, yes, no)))
    }

    fn match_expression(&mut self) -> Result<NodeId> {
        let start = self.take()?.start;
        let owner = self.owner_start();
        let scrutinee = self.expression_in(Context::BeforeBlock)?;
        self.expect("{")?;
        let inner = self.attributes(Style::Inner)?;
        let mark = self.scratch.len();
        while self.text()? != "}" {
            let owner = self.owner_start();
            let attrs = self.attributes(Style::Outer)?;
            let pattern = self.pattern(true, false)?;
            let guard = if self.eat("if")? {
                Some(self.condition(Context::Value)?)
            } else {
                None
            };
            self.expect("=>")?;
            let value = self.expression_in(Context::Arm)?;
            let arm = self.push(self.span(pattern).start, Syntax::Arm(pattern, guard, value));
            let arm = self.attach(arm, owner, attrs, None)?;
            self.scratch.push(arm);
            if !self.eat(",")?
                && self.text()? != "}"
                && !self.statement_boundary(value, Context::Arm)
            {
                return Err(self.error("expected comma after match arm")?);
            }
        }
        self.expect("}")?;
        let arms = self.list(mark);
        let expression = self.push(start, Syntax::Match(scrutinee, arms));
        self.attach(expression, owner, inner, Some(start))
    }

    fn closure(
        &mut self,
        start: Offset,
        (moving, asynchronous, static_): (bool, bool, bool),
        context: Context,
    ) -> Result<NodeId> {
        let mark = self.scratch.len();
        if !self.eat("||")? {
            self.expect("|")?;
            loop {
                if self.eat_half("|", "||")? {
                    break;
                }
                let owner = self.owner_start();
                let attrs = self.attributes(Style::Outer)?;
                let parameter_start = self.offset()?;
                let pattern = self.pattern(false, false)?;
                let ty = if self.eat(":")? {
                    Some(self.ty()?.0)
                } else {
                    None
                };
                let parameter = self.push(parameter_start, Syntax::Parameter(pattern, ty));
                let parameter = self.attach(parameter, owner, attrs, None)?;
                self.scratch.push(parameter);
                if !self.eat(",")? {
                    if !self.eat_half("|", "||")? {
                        return Err(self.error("expected punctuation")?);
                    }
                    break;
                }
            }
        }
        let parameters = self.list(mark);
        let (result, body) = if self.eat("->")? {
            (Some(self.ty()?.0), self.plain_block()?)
        } else {
            (None, self.expression_in(context.operand())?)
        };
        Ok(self.push(
            start,
            Syntax::Closure {
                moving,
                asynchronous,
                static_,
                parameters,
                result,
                body,
            },
        ))
    }
}
