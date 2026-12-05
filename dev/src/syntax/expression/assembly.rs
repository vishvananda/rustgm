//! Inline assembly arguments use the ordinary expression parser and its opaque inputs once.
use super::{Ast, Cursor, Kind, LexError, NORMAL, NodeId, P, Parser, Token, TokenKind};
use crate::syntax::{
    assembly::{self, Direction},
    ast::Syntax,
    interpolation::Inputs,
};
pub(crate) fn parse<'s>(
    source: &'s str,
    tokens: &'s [Token],
    inputs: &dyn Inputs,
) -> Result<Ast<'s>, LexError> {
    let mut parser = Parser::with_cursor(Cursor::from_tokens(source, tokens), true);
    parser.inputs = inputs;
    parser.has_opaque = !inputs.is_empty();
    let mut arguments = Vec::new();
    while let Some(token) = parser.cursor.peek(0)? {
        let start = token.start;
        let attributes = parser.attributes(false)?;
        for capture in &parser.ast.attributes[attributes.start as usize..attributes.end as usize] {
            if !matches!(
                capture.attribute.name(&capture.forest, source),
                Some("cfg" | "cfg_attr")
            ) {
                return Err(crate::syntax::token_tree::error(
                    capture.attribute.span.start,
                    "assembly arguments only support cfg and cfg_attr attributes",
                ));
            }
        }
        let token = parser.cursor.peek(0)?.ok_or_else(|| {
            crate::syntax::token_tree::error(start, "missing attributed assembly argument")
        })?;
        let arg = match parser.cursor.spelling(token) {
            "options" => parser.assembly_options(start)?,
            "clobber_abi" => parser.assembly_abis(start)?,
            _ => parser.assembly_argument(start)?,
        };
        arguments.push(parser.attach(attributes, arg)?);
        if !parser.eat(P::Comma)? && parser.cursor.peek(0)?.is_some() {
            return Err(parser.error("expected comma between assembly arguments")?);
        }
    }
    let start = tokens.first().map_or(0, |t| t.start);
    let mark = parser.scratch.len();
    parser.scratch.extend(arguments);
    let args = parser.list(mark)?;
    parser.ast.root = parser.node(start, Kind::InlineAssembly(args))?;
    Ok(parser.ast)
}

pub(crate) fn configured_arguments<L>(
    ast: &mut Syntax<L>,
    active: &mut [bool],
) -> Result<(), LexError> {
    let Kind::InlineAssembly(list) = ast.node(ast.root).kind else {
        return Err(crate::syntax::token_tree::error(
            0,
            "missing parsed assembly",
        ));
    };
    let mut end = list.start;
    let mut operands = false;
    for slot in list.start..list.end {
        let owner = ast.edges[slot as usize];
        if !active[owner.get() as usize] {
            continue;
        }
        let value = match ast.node(owner).kind {
            Kind::Attributed { value, .. } => {
                // The macro consumes this attribute owner. Keep its recorded
                // configuration and publish only the selected argument.
                active[owner.get() as usize] = false;
                value
            }
            _ => owner,
        };
        let node = ast.node(value);
        if matches!(node.kind, Kind::AssemblyTemplate { .. }) {
            if operands {
                return Err(crate::syntax::token_tree::error(
                    node.span.start,
                    "assembly templates must precede operands",
                ));
            }
        } else {
            operands = true;
        }
        ast.edges[end as usize] = value;
        end += 1;
    }
    if end == list.start
        || !matches!(
            ast.node(ast.edges[list.start as usize]).kind,
            Kind::AssemblyTemplate { .. }
        )
    {
        return Err(crate::syntax::token_tree::error(
            ast.node(ast.root).span.start,
            "assembly requires a template",
        ));
    }
    ast.nodes[ast.root.get() as usize].kind = Kind::InlineAssembly(super::List {
        start: list.start,
        end,
    });
    Ok(())
}
impl Parser<'_, '_> {
    fn assembly_options(&mut self, start: u32) -> Result<NodeId, LexError> {
        self.required()?;
        self.expect(P::OpenParen)?;
        let mut options = 0;
        while !self.eat(P::CloseParen)? {
            let token = self.required()?;
            let bit = assembly::option(self.cursor.spelling(token)).ok_or_else(|| {
                crate::syntax::token_tree::error(token.start, "unsupported assembly option")
            })?;
            if options & bit != 0 {
                return Err(crate::syntax::token_tree::error(
                    token.start,
                    "duplicate assembly option",
                ));
            }
            options |= bit;
            if !self.eat(P::Comma)? {
                self.expect(P::CloseParen)?;
                break;
            }
        }
        self.node(start, Kind::AssemblyOptions(options))
    }
    fn assembly_abis(&mut self, start: u32) -> Result<NodeId, LexError> {
        self.required()?;
        self.expect(P::OpenParen)?;
        let mut abis = 0;
        while !self.eat(P::CloseParen)? {
            let literal = self.required()?;
            let span = literal.start;
            let Some(crate::literal::Value::String(name)) =
                crate::literal::interpret(self.cursor.source, literal)?
            else {
                return Err(crate::syntax::token_tree::error(
                    span,
                    "expected ABI string literal",
                ));
            };
            let abi = assembly::clobber_abi(&name).ok_or_else(|| {
                crate::syntax::token_tree::error(span, "unsupported assembly clobber ABI")
            })?;
            if abis & abi != 0 {
                return Err(crate::syntax::token_tree::error(
                    span,
                    "duplicate assembly clobber ABI",
                ));
            }
            abis |= abi;
            if !self.eat(P::Comma)? {
                self.expect(P::CloseParen)?;
                break;
            }
        }
        if abis == 0 {
            return Err(crate::syntax::token_tree::error(
                start,
                "clobber_abi requires an ABI",
            ));
        }
        self.node(start, Kind::AssemblyOptions(abis))
    }
    fn assembly_argument(&mut self, start: u32) -> Result<NodeId, LexError> {
        let named = self
            .cursor
            .peek(1)?
            .is_some_and(|t| t.kind == TokenKind::Punctuation(P::Equal));
        let name = if named {
            let t = self.required()?;
            let name = self.node(
                t.start,
                Kind::Name(
                    crate::syntax::token_tree::Span {
                        start: t.start,
                        end: t.end,
                    },
                    None,
                ),
            )?;
            self.expect(P::Equal)?;
            Some(name)
        } else {
            None
        };
        let next = self
            .cursor
            .peek(0)?
            .ok_or_else(|| crate::syntax::token_tree::error(start, "missing assembly operand"))?;
        let direction = match self.cursor.spelling(next) {
            "in" => Some(Direction::In),
            "out" => Some(Direction::Out),
            "lateout" => Some(Direction::LateOut),
            "inout" => Some(Direction::InOut),
            "inlateout" => Some(Direction::InLateOut),
            "const" => Some(Direction::Const),
            "sym" => Some(Direction::Sym),
            "label" => Some(Direction::Label),
            _ => None,
        };
        let argument = if let Some(direction) = direction {
            self.required()?;
            let register = if matches!(
                direction,
                Direction::Const | Direction::Sym | Direction::Label
            ) {
                None
            } else {
                Some(self.assembly_register()?)
            };
            let mut input = None;
            let mut output = None;
            if matches!(direction, Direction::Out | Direction::LateOut) {
                if !self.eat_word(super::Word::Underscore)? {
                    output = Some(self.expr(0, NORMAL)?);
                }
            } else {
                input = Some(self.assembly_input(direction, next.start)?);
                if matches!(direction, Direction::InOut | Direction::InLateOut) {
                    if self.eat(P::FatArrow)? {
                        if !self.eat_word(super::Word::Underscore)? {
                            output = Some(self.expr(0, NORMAL)?);
                        }
                    } else {
                        output = input;
                    }
                }
            }
            self.node(
                start,
                Kind::AssemblyOperand {
                    direction,
                    register,
                    input,
                    output,
                    name,
                },
            )?
        } else {
            if name.is_some() {
                return Err(self.error("assembly templates must precede operands")?);
            }
            let expression = self.expr(0, NORMAL)?;
            self.node(
                start,
                Kind::AssemblyTemplate {
                    value: expression,
                    pieces: super::List { start: 0, end: 0 },
                },
            )?
        };
        Ok(argument)
    }

    fn assembly_input(&mut self, direction: Direction, start: u32) -> Result<NodeId, LexError> {
        if direction == Direction::Label {
            return self.block(super::BlockFlavor::Plain);
        }
        let value = self.expr(0, NORMAL)?;
        if direction != Direction::Const {
            return Ok(value);
        }
        // An assembly const operand is evaluated as its own anonymous body.
        self.node(
            start,
            Kind::Block {
                flavor: super::BlockFlavor::Const,
                statements: super::List { start: 0, end: 0 },
                tail: Some(value),
            },
        )
    }

    fn assembly_register(&mut self) -> Result<NodeId, LexError> {
        self.expect(P::OpenParen)?;
        let token = self.required()?;
        let explicit = matches!(token.kind, TokenKind::String | TokenKind::RawString);
        let value = if explicit {
            let value = crate::literal::interpret(self.cursor.source, token)?.ok_or_else(|| {
                crate::syntax::token_tree::error(token.start, "invalid explicit assembly register")
            })?;
            let id = u32::try_from(self.ast.literals.len()).map_err(|_| {
                crate::syntax::token_tree::error(token.start, "too many assembly register literals")
            })?;
            self.ast.literals.push(value);
            self.node(token.start, Kind::Literal(id))?
        } else {
            self.node(
                token.start,
                Kind::Name(
                    crate::syntax::token_tree::Span {
                        start: token.start,
                        end: token.end,
                    },
                    None,
                ),
            )?
        };
        self.expect(P::CloseParen)?;
        self.node(token.start, Kind::AssemblyRegister { explicit, value })
    }
}
