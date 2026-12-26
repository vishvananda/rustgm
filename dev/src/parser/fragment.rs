use std::ops::Range;

use crate::identifier;
use crate::lexer::{Kind, Lexed};
use crate::source::{Diagnostic, Offset, Source, Span, Spelling};
use crate::syntax::items::Visibility;
use crate::syntax::{Arena, Attachment, NodeId, Syntax, configuration};
use crate::token_tree::{Style, TreeId};

use super::expression::Context;
use super::generics::PathMode;
use super::items::Owner;
use super::{MacroEvent, MacroSite, Parser, Result};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[repr(u8)]
pub(crate) enum FragmentKind {
    Block,
    Expr,
    Expr2021,
    Ident,
    Item,
    Lifetime,
    Literal,
    Meta,
    Pat,
    PatParam,
    Path,
    Stmt,
    Tt,
    Ty,
    Vis,
}

impl FragmentKind {
    const ALL: [Self; 15] = [
        Self::Block,
        Self::Expr,
        Self::Expr2021,
        Self::Ident,
        Self::Item,
        Self::Lifetime,
        Self::Literal,
        Self::Meta,
        Self::Pat,
        Self::PatParam,
        Self::Path,
        Self::Stmt,
        Self::Tt,
        Self::Ty,
        Self::Vis,
    ];

    pub(crate) fn parse(name: &str) -> Option<Self> {
        let name = name.strip_prefix("r#").unwrap_or(name);
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Expr => "expr",
            Self::Expr2021 => "expr_2021",
            Self::Ident => "ident",
            Self::Item => "item",
            Self::Lifetime => "lifetime",
            Self::Literal => "literal",
            Self::Meta => "meta",
            Self::Pat => "pat",
            Self::PatParam => "pat_param",
            Self::Path => "path",
            Self::Stmt => "stmt",
            Self::Tt => "tt",
            Self::Ty => "ty",
            Self::Vis => "vis",
        }
    }

    pub(crate) fn transparent(self) -> bool {
        matches!(self, Self::Ident | Self::Lifetime | Self::Tt)
    }

    pub(crate) fn opaque_token(self, index: u32) -> u32 {
        debug_assert!(index < (1 << 28));
        index | ((self as u32) << 28)
    }

    pub(crate) fn opaque_index(token: u32) -> usize {
        (token & ((1 << 28) - 1)) as usize
    }

    pub(crate) fn opaque_kind(token: u32) -> Self {
        Self::ALL[(token >> 28) as usize]
    }

    /// Whether a capture of this kind may begin at a forwarded fragment, as
    /// rustc's `nonterminal_may_begin_with` decides for a metavariable. The
    /// fragment parser then reads the forwarded fragment inside a larger one,
    /// such as a forwarded visibility before `fn` in an item, or fails.
    pub(crate) fn may_begin_with_opaque(self, actual: Self) -> bool {
        match self {
            Self::Item | Self::Stmt | Self::Tt | Self::Vis => true,
            Self::Block => matches!(
                actual,
                Self::Block | Self::Stmt | Self::Expr | Self::Expr2021 | Self::Literal
            ),
            _ => self.accepts_opaque(actual),
        }
    }

    pub(crate) fn accepts_opaque(self, actual: Self) -> bool {
        self == actual
            || match self {
                Self::Expr | Self::Expr2021 => matches!(
                    actual,
                    Self::Expr | Self::Expr2021 | Self::Literal | Self::Path | Self::Block
                ),
                Self::Pat | Self::PatParam => matches!(
                    actual,
                    Self::Pat | Self::PatParam | Self::Literal | Self::Path
                ),
                Self::Ty => actual == Self::Path,
                Self::Tt => true,
                _ => false,
            }
    }

    pub(crate) fn can_begin(
        self,
        kind: Kind,
        spelling: &str,
        edition: crate::edition::Edition,
    ) -> bool {
        use FragmentKind as F;
        use Kind as K;
        if matches!(spelling, ")" | "]" | "}") {
            return false;
        }
        let name = || identifier::name_in(kind, spelling, edition).is_some();
        let word = matches!(kind, K::Identifier | K::RawIdentifier);
        let path = || {
            kind == K::CrateRoot
                || spelling == "::"
                || matches!(spelling, "self" | "Self" | "super" | "crate")
                || name()
        };
        let literal = || crate::literal::is_literal_kind(kind, spelling);
        match self {
            F::Ident => word && spelling != "_",
            F::Lifetime => matches!(kind, K::Lifetime | K::RawLifetime),
            F::Tt | F::Item | F::Stmt => true,
            F::Block => spelling == "{",
            F::Literal => spelling == "-" || literal(),
            F::Path => path(),
            F::Meta => word || spelling == "::",
            F::Expr | F::Expr2021 => {
                if matches!(spelling, "_" | "const") {
                    return self == F::Expr;
                }
                super::expression::can_begin_expression(true, false, kind, spelling, edition)
            }
            F::Pat | F::PatParam => {
                path()
                    || literal()
                    || matches!(
                        spelling,
                        "_" | "&"
                            | "&&"
                            | "("
                            | "["
                            | "-"
                            | ".."
                            | "..="
                            | "<"
                            | "<<"
                            | "<-"
                            | "ref"
                            | "mut"
                            | "const"
                    )
                    || (self == F::Pat && spelling == "|")
            }
            F::Ty => Self::starts_type(kind, spelling, edition),
            F::Vis => word || spelling == "," || Self::starts_type(kind, spelling, edition),
        }
    }

    pub(crate) fn starts_type(
        kind: Kind,
        spelling: &str,
        edition: crate::edition::Edition,
    ) -> bool {
        identifier::name_in(kind, spelling, edition).is_some()
            || matches!(kind, Kind::Lifetime | Kind::RawLifetime | Kind::CrateRoot)
            || matches!(
                spelling,
                "(" | "["
                    | "!"
                    | "*"
                    | "&"
                    | "&&"
                    | "<"
                    | "<<"
                    | "<-"
                    | "::"
                    | "_"
                    | "fn"
                    | "unsafe"
                    | "extern"
                    | "for"
                    | "dyn"
                    | "impl"
                    | "?"
                    | "self"
                    | "Self"
                    | "super"
                    | "crate"
            )
    }
}

#[allow(
    dead_code,
    reason = "the expansion session installs typed fragment roots"
)]
pub(crate) enum FragmentRoot {
    Syntax(NodeId),
    Meta {
        path: Span,
        input: MetaInput,
        unsafe_wrapped: bool,
    },
    Visibility(Visibility),
}

#[allow(
    dead_code,
    reason = "the expansion session consumes metadata fragments"
)]
pub(crate) enum MetaInput {
    Word,
    Group(Range<TreeId>),
    Value(NodeId),
}

#[derive(Default)]
pub(crate) struct FragmentScratch {
    scratch: Vec<NodeId>,
}

pub(crate) struct FragmentSide {
    pub(crate) events: Vec<MacroEvent>,
    pub(crate) attachments: Vec<Attachment>,
    pub(crate) deferred: Vec<NodeId>,
}

pub(crate) trait OpaqueFragments {
    fn procedural_items(&self) -> bool;
    fn visibility(&self, token: Lexed, arena: &mut Arena) -> Result<Visibility>;

    /// Push the forwarded fragment in reverse so nested fragments are
    /// consumed before the remainder of the enclosing attribute.
    fn push_meta_tokens(&self, token: Lexed, pending: &mut Vec<Lexed>) -> Result<()>;

    fn install(
        &self,
        token: Lexed,
        arena: &mut Arena,
        attachments: &mut Vec<Attachment>,
        deferred: &mut Vec<NodeId>,
        events: &mut Vec<MacroEvent>,
    ) -> Result<NodeId>;
}

pub(crate) fn parse_include(
    source: &Source,
    site: MacroSite,
    options: &crate::cfg::Options,
    atomic: bool,
) -> Result<(Arena, NodeId, configuration::Configuration, Vec<MacroEvent>)> {
    let mut parser = Parser::<true>::new(source);
    parser.definitions = Some(Vec::new());
    parser.macro_events = Some(Vec::new());
    parser.procedural_items = options.parsing.procedural_items;
    let root = if let MacroSite::Items(owner) = site {
        let children = parser.item_list(owner.into(), "")?;
        parser.push(0, Syntax::Expansion(children, None))
    } else {
        parser.cursor.lexer = crate::lexer::Lexer::included_expression(source);
        let expr = parser.expression()?;
        if parser.peek()?.is_some() {
            return Err(parser.error("include expected a single expression")?);
        }
        if site == MacroSite::Statements {
            parser.push(
                parser.span(expr).start,
                Syntax::Expansion(crate::syntax::Children::default(), Some(expr)),
            )
        } else {
            expr
        }
    };
    let cfg = configuration::configure(
        source,
        options,
        &mut parser.arena,
        &parser.attachments,
        &parser.deferred,
        true,
        Some(crate::cfg::ExpansionFacts {
            atomic,
            allowance: None,
            captured: None,
        }),
    )?;
    super::items::check_kept_definitions(parser.definitions.take(), &cfg)?;
    let events = std::mem::take(parser.required_events()?);
    Ok((parser.arena, root, cfg, events))
}

pub(crate) fn parse_expansion(
    source: &Source,
    tokens: &mut dyn Iterator<Item = Lexed>,
    site: MacroSite,
    span: Span,
    arena: &mut Arena,
    scratch: &mut FragmentScratch,
    (options, configuration, opaque, facts): (
        &crate::cfg::Options,
        &mut configuration::Configuration,
        &dyn OpaqueFragments,
        crate::cfg::ExpansionFacts<'_>,
    ),
) -> Result<(NodeId, Vec<MacroEvent>)> {
    let mut parser = Parser::<true, true>::new(source);
    parser.cursor.classified = Some(tokens);
    parser.cursor.end = span.start;
    parser.arena = std::mem::take(arena);
    parser.scratch = std::mem::take(&mut scratch.scratch);
    parser.definitions = Some(Vec::new());
    parser.macro_events = Some(Vec::new());
    parser.procedural_items = options.parsing.procedural_items;
    parser.opaque = Some(opaque);
    let first_node = parser.arena.len();
    let result = (|| {
        let root = match site {
            MacroSite::EagerArguments | MacroSite::FormatArguments => {
                let named_keywords = site == MacroSite::FormatArguments;
                let has_arguments = parser.peek()?.is_some();
                let start = if has_arguments { parser.offset()? } else { 0 };
                let mark = parser.scratch.len();
                while let Some(first) = parser.peek()? {
                    let argument = if named_keywords
                        && first.token.kind == Kind::Identifier
                        && parser.grammar_text(first) != "_"
                        && parser
                            .cursor
                            .peek_next()?
                            .is_some_and(|next| parser.grammar_text(next) == "=")
                    {
                        let name_span = parser.take()?;
                        let name = parser.arena.push(name_span, Syntax::Name);
                        let eq_span = parser.take()?;
                        let operator = crate::syntax::BinaryOperator {
                            kind: crate::syntax::BinaryOp::Assign,
                            start: eq_span.start,
                        };
                        let value = parser.expression()?;
                        parser.push(name_span.start, Syntax::Binary(operator, name, value))
                    } else {
                        parser.expression()?
                    };
                    parser.scratch.push(argument);
                    if !parser.eat(",")? {
                        break;
                    }
                }
                let arguments = parser.list(mark);
                if !has_arguments {
                    parser.cursor.end = 0;
                }
                parser.push(start, Syntax::Expansion(arguments, None))
            }
            MacroSite::AssemblyArguments => parser.assembly_arguments(span.start)?,
            MacroSite::Items(owner) => {
                let items = parser.item_list(owner.into(), "")?;
                parser.push(span.start, Syntax::Expansion(items, None))
            }
            MacroSite::Statements => parser.expanded_statements(span.start)?,
            MacroSite::Pattern => parser.pattern(true, false)?,
            MacroSite::Type => parser.ty()?.0,
            MacroSite::PatternType => {
                let base = parser.ty()?.0;
                if !parser.eat("is")? {
                    return Err(parser.error("pattern type requires `is` followed by a pattern")?);
                }
                let pattern = if parser.eat("!")? {
                    if !parser.eat("null")? {
                        return Err(parser.error("expected `null` after `!` in a type pattern")?);
                    }
                    None
                } else {
                    Some(parser.pattern(true, false)?)
                };
                let parts = [base, pattern.unwrap_or(base)];
                let list = parser.arena.list(&parts[..=usize::from(pattern.is_some())]);
                parser.push(
                    span.start,
                    Syntax::Type(crate::syntax::TypeFlavor::Pattern, list),
                )
            }
            MacroSite::Expression => parser.expression()?,
            MacroSite::ExpressionAllowSemi => {
                let expr = parser.expression()?;
                if parser
                    .peek()?
                    .is_some_and(|token| parser.grammar_text(token) == ";")
                    && parser.cursor.peek_next()?.is_none()
                {
                    parser.take()?;
                }
                expr
            }
        };
        if parser.peek()?.is_some() {
            return Err(Diagnostic {
                offset: parser.offset()?,
                message: "unexpected token after macro expansion",
            });
        }
        configuration::configure_appended(
            source,
            options,
            &mut parser.arena,
            &parser.attachments,
            &parser.deferred,
            true,
            Some(facts),
            configuration,
            first_node,
        )?;
        super::items::check_kept_definitions(parser.definitions.take(), configuration)?;
        Ok((root, std::mem::take(parser.required_events()?)))
    })();
    *arena = parser.arena;
    parser.scratch.clear();
    scratch.scratch = parser.scratch;
    result
}

pub(crate) struct ParsedFragment {
    #[allow(
        dead_code,
        reason = "the expansion session installs typed fragment roots"
    )]
    pub(crate) root: FragmentRoot,
    pub(crate) nodes: u32,
    pub(crate) side: Option<Box<FragmentSide>>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "fragment input boundary and reusable parser state"
)]
pub(crate) fn parse_fragment(
    source: Spelling<'_>,
    tokens: &mut dyn Iterator<Item = Lexed>,
    kind: FragmentKind,
    arena: &mut Arena,
    scratch: &mut FragmentScratch,
    start: Offset,
    eof: Offset,
    opaque: Option<&dyn OpaqueFragments>,
) -> Result<(ParsedFragment, Option<Offset>)> {
    let mut parser = Parser::<true, true>::new(source.original());
    parser.fragment_spelling = source;
    parser.cursor.classified = Some(tokens);
    parser.cursor.end = start;
    parser.arena = std::mem::take(arena);
    parser.scratch = std::mem::take(&mut scratch.scratch);
    parser.macro_events = opaque.map(|_| Vec::new());
    parser.procedural_items = opaque.is_some_and(OpaqueFragments::procedural_items);
    parser.opaque = opaque;
    let first = parser.arena.len();
    let root = (|| {
        Ok(match kind {
            FragmentKind::Block => {
                let block = parser.plain_block()?;
                if matches!(parser.arena.node(block).kind, Syntax::Attributed(..)) {
                    return Err(Diagnostic {
                        offset: parser.offset()?.max(parser.span(block).end),
                        message: "block fragment cannot contain inner attributes",
                    });
                }
                FragmentRoot::Syntax(block)
            }
            FragmentKind::Expr | FragmentKind::Expr2021 => {
                FragmentRoot::Syntax(parser.expression()?)
            }
            FragmentKind::Item => FragmentRoot::Syntax(parser.fragment_item()?),
            FragmentKind::Literal => FragmentRoot::Syntax(parser.fragment_literal()?),
            FragmentKind::Meta => parser.fragment_meta()?,
            FragmentKind::Pat | FragmentKind::PatParam => {
                FragmentRoot::Syntax(parser.pattern(kind == FragmentKind::Pat, false)?)
            }
            FragmentKind::Path => FragmentRoot::Syntax(parser.path_in(PathMode::Type)?),
            FragmentKind::Stmt => FragmentRoot::Syntax(parser.fragment_statement()?),
            FragmentKind::Ty => FragmentRoot::Syntax(parser.ty()?.0),
            FragmentKind::Vis => FragmentRoot::Visibility(parser.visibility(true)?),
            FragmentKind::Ident | FragmentKind::Lifetime | FragmentKind::Tt => unreachable!(),
        })
    })()
    .map_err(|mut diagnostic| {
        if diagnostic.offset == parser.cursor.end && parser.peek().is_ok_and(|next| next.is_none())
        {
            diagnostic.offset = eof;
        }
        diagnostic
    })?;
    let next = parser.peek()?.map(|token| token.token.span.start);
    let nodes = parser.table_index(parser.arena.len() - first)?;
    let side = parser.macro_events.take().map(|events| {
        Box::new(FragmentSide {
            events,
            attachments: parser.attachments,
            deferred: parser.deferred,
        })
    });
    *arena = parser.arena;
    scratch.scratch = parser.scratch;
    Ok((ParsedFragment { root, nodes, side }, next))
}

impl Parser<'_, true, true> {
    fn fragment_item(&mut self) -> Result<NodeId> {
        let owner = self.owner_start();
        let attrs = self.attributes(Style::Outer)?;
        self.attributed_item(Owner::Fragment, owner, attrs)
    }

    fn fragment_statement(&mut self) -> Result<NodeId> {
        let owner = self.owner_start();
        let attrs = self.attributes(Style::Outer)?;
        let spelling = self.text()?;
        let node = match spelling {
            ";" => {
                let span = self.take()?;
                self.arena.push(span, Syntax::EmptyStatement)
            }
            "let" => self.let_statement(false, false)?,
            "super" if self.next_text()? == "let" => self.let_statement(false, true)?,
            _ if self.starts_item(spelling)? => {
                return self.attributed_item(Owner::Fragment, owner, attrs);
            }
            _ => {
                let expr = self.expression_in(Context::Statement)?;
                self.push(self.span(expr).start, Syntax::Statement(expr, false))
            }
        };
        self.attach(node, owner, attrs, None)
    }

    fn fragment_literal(&mut self) -> Result<NodeId> {
        let start = self.offset()?;
        let negative = self.eat("-")?;
        let Some(literal) = self.literal()? else {
            return Err(self.error("expected literal")?);
        };
        Ok(if negative {
            self.push(
                start,
                Syntax::Unary(crate::syntax::UnaryOp::Negate, literal),
            )
        } else {
            literal
        })
    }

    fn fragment_meta(&mut self) -> Result<FragmentRoot> {
        let unsafe_wrapped = self.eat("unsafe")?;
        if unsafe_wrapped {
            self.expect("(")?;
        }
        let mark = self.arena.path_mark();
        let path = self.path_in(PathMode::Attribute)?;
        let path = self.span(path);
        // The attribute path belongs to metadata, not the parsed value arena.
        self.arena.release_path(mark);
        let input = if self.eat("=")? {
            MetaInput::Value(self.expression()?)
        } else if matches!(self.text()?, "(" | "[" | "{") {
            let spelling = self.spelling_view();
            MetaInput::Group(self.arena.forest.capture(spelling, || self.cursor.take())?)
        } else {
            MetaInput::Word
        };
        if unsafe_wrapped {
            self.expect(")")?;
        }
        Ok(FragmentRoot::Meta {
            path,
            input,
            unsafe_wrapped,
        })
    }
}
