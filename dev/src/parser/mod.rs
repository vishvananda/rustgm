mod asm_operands;
mod attributes;
mod body;
mod expression;
pub(crate) mod fragment;
mod generics;
mod items;
mod pattern;
mod ty;

use crate::identifier;
use crate::lexer::{Kind, Lexed, Lexer, Token};
use crate::literal;
use crate::source::{Diagnostic, Offset, Source, Span, Spelling};
use crate::syntax::{Arena, Attachment, Children, NodeId, Syntax};

pub(crate) use fragment::{
    FragmentKind, FragmentScratch, OpaqueFragments, ParsedFragment, parse_expansion,
    parse_fragment, parse_include,
};
pub(crate) use items::{
    has_atomic_feature, parse_crate, parse_expanding_crate, parse_macro_crate, parse_named_crate,
};

#[derive(Clone, Copy)]
pub(crate) enum ItemError {
    MissingDefinition,
    ExternalDefinition,
    ExternalBounds,
    ExternalGenerics,
    ExternalWhere,
}

impl ItemError {
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::MissingDefinition => "item requires a definition",
            Self::ExternalDefinition => "external item cannot have a definition",
            Self::ExternalBounds => "bounds on `type`s in `extern` blocks have no effect",
            Self::ExternalGenerics => {
                "`type`s inside `extern` blocks cannot have generic parameters"
            }
            Self::ExternalWhere => "`type`s inside `extern` blocks cannot have `where` clauses",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum MacroEvent {
    InvalidItem(NodeId, Offset, ItemError),
    EnterAttributed(NodeId, ItemOwner),
    ExitAttributed(NodeId),
    CheckAttributes(NodeId),
    EnterScope,
    EnterFunction(NodeId),
    ExitScope,
    EnterModule(NodeId),
    ExitModule(NodeId),
    FileModule(NodeId),
    Definition(NodeId),
    Item(NodeId, bool),
    Invocation(NodeId, MacroSite),
}

impl MacroEvent {
    pub(crate) fn relocated(self, node: impl Fn(NodeId) -> NodeId) -> Self {
        match self {
            Self::EnterAttributed(owner, grammar) => Self::EnterAttributed(node(owner), grammar),
            Self::ExitAttributed(first) => Self::ExitAttributed(node(first)),
            Self::InvalidItem(id, offset, error) => Self::InvalidItem(node(id), offset, error),
            Self::CheckAttributes(id) => Self::CheckAttributes(node(id)),
            Self::EnterFunction(id) => Self::EnterFunction(node(id)),
            Self::EnterModule(id) => Self::EnterModule(node(id)),
            Self::ExitModule(id) => Self::ExitModule(node(id)),
            Self::FileModule(id) => Self::FileModule(node(id)),
            Self::Definition(id) => Self::Definition(node(id)),
            Self::Item(id, locals) => Self::Item(node(id), locals),
            Self::Invocation(id, site) => Self::Invocation(node(id), site),
            event => event,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MacroSite {
    Expression,
    ExpressionAllowSemi,
    Statements,
    Pattern,
    Type,
    PatternType,
    Items(ItemOwner),
    EagerArguments,
    FormatArguments,
    AssemblyArguments,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ItemOwner {
    Free,
    Trait,
    Impl,
    External,
}

type Result<T> = std::result::Result<T, Diagnostic>;

pub(crate) fn parse(source: &Source) -> Result<(Arena, NodeId)> {
    let mut parser = Parser::<false>::new(source);
    let root = parser.expression()?;
    if parser.peek()?.is_some() {
        return Err(parser.error("unexpected token after expression")?);
    }
    Ok((parser.arena, root))
}

struct Cursor<'source, const CRATE_MODE: bool, const CLASSIFIED: bool> {
    lexer: Lexer<'source>,
    classified: Option<&'source mut dyn Iterator<Item = Lexed>>,
    first: Option<Lexed>,
    second: Option<Lexed>,
    third: Option<Lexed>,
    fourth: Option<Lexed>,
    end: Offset,
}

impl<'source, const CRATE_MODE: bool, const CLASSIFIED: bool>
    Cursor<'source, CRATE_MODE, CLASSIFIED>
{
    fn new(source: &'source Source) -> Self {
        Self {
            lexer: Lexer::new(source),
            classified: None,
            first: None,
            second: None,
            third: None,
            fourth: None,
            end: 0,
        }
    }

    #[inline]
    fn next_significant(&mut self) -> Result<Option<Lexed>> {
        let next = if CLASSIFIED {
            let input = self.classified.as_mut().ok_or(Diagnostic {
                offset: self.end,
                message: "missing classified token stream",
            })?;
            input.next()
        } else {
            self.lexer.next_significant()?
        };
        // The lexer already applied the source edition. Diagnose the token
        // even in a group that a macro can consume without parsing a fragment.
        if let Some(lexed) = next
            && lexed.token.kind == Kind::UnknownPrefix
        {
            return Err(Diagnostic {
                offset: lexed.token.span.start,
                message: "reserved prefix",
            });
        }
        Ok(next)
    }

    fn peek(&mut self) -> Result<Option<Lexed>> {
        if self.first.is_none() {
            self.first = self.next_significant()?;
        }
        Ok(self.first)
    }

    fn peek_next(&mut self) -> Result<Option<Lexed>> {
        if self.peek()?.is_some() && self.second.is_none() {
            self.second = self.next_significant()?;
        }
        Ok(self.second)
    }

    fn peek_third(&mut self) -> Result<Option<Lexed>> {
        if self.peek_next()?.is_some() && self.third.is_none() {
            self.third = self.next_significant()?;
        }
        Ok(self.third)
    }

    fn peek_fourth(&mut self) -> Result<Option<Lexed>> {
        if self.peek_third()?.is_some() && self.fourth.is_none() {
            self.fourth = self.next_significant()?;
        }
        Ok(self.fourth)
    }

    fn take(&mut self) -> Result<Option<Lexed>> {
        let item = self.peek()?;
        self.first = self.second.take();
        if CRATE_MODE && self.third.is_some() {
            self.second = self.third.take();
            self.third = self.fourth.take();
        }
        if let Some(item) = item {
            self.end = item.token.span.end;
        }
        Ok(item)
    }

    fn keep_punctuation(&mut self, span: Span) {
        self.first = Some(Lexed {
            token: Token {
                span,
                kind: Kind::Punctuation,
            },
            suffix_start: span.end,
        });
        self.end = span.start;
    }
}

// Specialize the shared grammar for the selected entry point so standalone
// expressions avoid crate configuration and third-token lookahead checks.
struct Parser<'source, const CRATE_MODE: bool, const CLASSIFIED: bool = false> {
    source: &'source Source,
    fragment_spelling: Spelling<'source>,
    cursor: Cursor<'source, CRATE_MODE, CLASSIFIED>,
    arena: Arena,
    scratch: Vec<NodeId>,
    depth: u8,
    attachments: Vec<Attachment>,
    deferred: Vec<NodeId>,
    /// Definition errors that a crate parse reports only for syntax its
    /// configuration keeps, each with a node inside its item.
    definitions: Option<Vec<(NodeId, Diagnostic)>>,
    macro_events: Option<Vec<MacroEvent>>,
    procedural_items: bool,
    opaque: Option<&'source dyn OpaqueFragments>,
    macro_definitions: u32,
}

impl<'source, const CRATE_MODE: bool, const CLASSIFIED: bool>
    Parser<'source, CRATE_MODE, CLASSIFIED>
{
    fn new(source: &'source Source) -> Self {
        Self {
            source,
            fragment_spelling: Spelling::Physical(source),
            cursor: Cursor::new(source),
            arena: Arena::default(),
            scratch: Vec::new(),
            depth: 0,
            attachments: Vec::new(),
            deferred: Vec::new(),
            definitions: None,
            macro_events: None,
            procedural_items: false,
            opaque: None,
            macro_definitions: 0,
        }
    }

    fn macro_event(&mut self, event: MacroEvent) {
        if CRATE_MODE && let Some(events) = &mut self.macro_events {
            events.push(event);
        }
    }

    fn statement_macro(&mut self, node: NodeId, semicolon: bool) {
        if let Some(events) = &mut self.macro_events
            && let Some(MacroEvent::Invocation(call, site)) = events.last_mut()
            && *call == node
            && let Syntax::Macro(_, capture) = self.arena.node(node).kind
        {
            let trees = &self.arena.captures[capture as usize];
            let braced = matches!(
                self.arena.forest.nodes[trees.start as usize].kind,
                crate::token_tree::TreeKind::Group(crate::token_tree::Delimiter::Brace)
            );
            if semicolon || braced {
                *site = MacroSite::Statements;
            }
        }
    }

    #[inline]
    fn spelling_view(&self) -> Spelling<'source> {
        if CLASSIFIED {
            self.fragment_spelling
        } else {
            Spelling::Physical(self.source)
        }
    }

    #[inline]
    fn spelling(&self, span: Span) -> &'source str {
        self.spelling_view().spelling(span)
    }

    fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let limit = if CRATE_MODE { 128 } else { 255 };
        if self.depth == limit {
            return Err(self.error("syntax nesting limit exceeded")?);
        }
        self.depth += 1;
        let result = parse(self);
        self.depth -= 1;
        result
    }

    fn peek(&mut self) -> Result<Option<Lexed>> {
        self.cursor.peek()
    }

    fn text(&mut self) -> Result<&'source str> {
        Ok(self.peek()?.map_or("", |lexed| self.grammar_text(lexed)))
    }

    fn next_text(&mut self) -> Result<&'source str> {
        Ok(self
            .cursor
            .peek_next()?
            .map_or("", |lexed| self.grammar_text(lexed)))
    }

    fn third_text(&mut self) -> Result<&'source str> {
        Ok(self
            .cursor
            .peek_third()?
            .map_or("", |lexed| self.grammar_text(lexed)))
    }

    fn grammar_text(&self, lexed: Lexed) -> &'source str {
        if CLASSIFIED && lexed.token.kind == Kind::OpaqueFragment {
            "<opaque>"
        } else {
            self.spelling(lexed.token.span)
        }
    }

    fn opaque_kind(&mut self) -> Result<Option<FragmentKind>> {
        if !CLASSIFIED {
            return Ok(None);
        }
        Ok(self
            .peek()?
            .filter(|token| token.token.kind == Kind::OpaqueFragment)
            .map(|token| FragmentKind::opaque_kind(token.suffix_start)))
    }

    fn install_opaque(&mut self, requested: FragmentKind) -> Result<Option<NodeId>> {
        let Some(kind) = self.opaque_kind()? else {
            return Ok(None);
        };
        self.install_opaque_kind(requested, kind).map(Some)
    }

    fn install_opaque_kind(
        &mut self,
        requested: FragmentKind,
        kind: FragmentKind,
    ) -> Result<NodeId> {
        // A transcribed literal expression is valid pattern syntax. The
        // macro matcher still treats expr and pat as different fragments.
        let expression_pattern = requested == FragmentKind::Pat
            && matches!(kind, FragmentKind::Expr | FragmentKind::Expr2021);
        if !expression_pattern && !requested.accepts_opaque(kind) {
            return Err(self.error("opaque fragment is not allowed in this position")?);
        }
        let token = self.take_token()?;
        let resolver = self.opaque.ok_or(Diagnostic {
            offset: token.token.span.start,
            message: "opaque fragment is not available in this parser",
        })?;
        let root = resolver.install(
            token,
            &mut self.arena,
            &mut self.attachments,
            &mut self.deferred,
            self.macro_events.as_mut().ok_or(Diagnostic {
                offset: token.token.span.start,
                message: "opaque fragment requires a macro event stream",
            })?,
        )?;
        if expression_pattern && !self.literal_pattern_fragment(root) {
            return Err(Diagnostic {
                offset: token.token.span.start,
                message: "arbitrary expressions aren't allowed in patterns",
            });
        }
        Ok(root)
    }

    fn offset(&mut self) -> Result<Offset> {
        Ok(self
            .peek()?
            .map_or(self.cursor.end, |lexed| lexed.token.span.start))
    }

    fn error(&mut self, message: &'static str) -> Result<Diagnostic> {
        Ok(Diagnostic {
            offset: self.offset()?,
            message,
        })
    }

    fn current_token(&mut self) -> Result<Token> {
        self.peek()?.map(|lexed| lexed.token).ok_or(Diagnostic {
            offset: self.cursor.end,
            message: "expected a token",
        })
    }

    fn take_token(&mut self) -> Result<Lexed> {
        self.cursor.take()?.ok_or(Diagnostic {
            offset: self.cursor.end,
            message: "expected a token",
        })
    }

    fn take(&mut self) -> Result<Span> {
        Ok(self.take_token()?.token.span)
    }

    fn table_index(&self, index: usize) -> Result<u32> {
        u32::try_from(index).map_err(|_| Diagnostic {
            offset: self.cursor.end,
            message: "syntax table exceeds its index limit",
        })
    }

    fn required_events(&mut self) -> Result<&mut Vec<MacroEvent>> {
        self.macro_events.as_mut().ok_or(Diagnostic {
            offset: self.cursor.end,
            message: "missing macro event stream",
        })
    }

    fn eat(&mut self, spelling: &str) -> Result<bool> {
        if self.text()? != spelling {
            return Ok(false);
        }
        self.take()?;
        Ok(true)
    }

    fn expect(&mut self, spelling: &str) -> Result<()> {
        if self.eat(spelling)? {
            Ok(())
        } else {
            Err(self.error("expected punctuation")?)
        }
    }

    // A compound token can supply one character now and one to the next
    // grammar position (nested references and adjacent closure pipes).
    fn eat_half(&mut self, single: &str, double: &str) -> Result<bool> {
        if self.text()? == double {
            let mut span = self.current_token()?.span;
            span.start += 1;
            self.cursor.keep_punctuation(span);
            Ok(true)
        } else {
            self.eat(single)
        }
    }

    fn span(&self, id: NodeId) -> Span {
        self.arena.node(id).span
    }

    fn push(&mut self, start: Offset, kind: Syntax) -> NodeId {
        self.arena.push(
            Span {
                start,
                end: self.cursor.end,
            },
            kind,
        )
    }

    fn list(&mut self, mark: usize) -> Children {
        let list = self.arena.list(&self.scratch[mark..]);
        self.scratch.truncate(mark);
        list
    }

    fn comma_list(
        &mut self,
        close: &str,
        first: Option<NodeId>,
        mut entry: impl FnMut(&mut Self) -> Result<NodeId>,
    ) -> Result<Children> {
        let mark = self.scratch.len();
        if let Some(first) = first {
            self.scratch.push(first);
        }
        while self.text()? != close {
            let child = entry(self)?;
            self.scratch.push(child);
            if !self.eat(",")? {
                break;
            }
        }
        self.expect(close)?;
        Ok(self.list(mark))
    }

    fn identifier(&mut self) -> Result<Span> {
        if self.peek()?.is_some_and(|lexed| self.name(lexed.token)) {
            self.take()
        } else {
            Err(self.error("expected identifier")?)
        }
    }

    fn name(&self, token: Token) -> bool {
        let spelling = self.spelling_view();
        identifier::name_in(
            token.kind,
            spelling.spelling(token.span),
            spelling.keyword_edition(token.span),
        )
        .is_some()
    }

    fn path_segment(&mut self) -> Result<NodeId> {
        if CLASSIFIED
            && let Some(token) = self.peek()?
            && token.token.kind == Kind::CrateRoot
        {
            let span = self.take()?;
            return Ok(self.arena.push(span, Syntax::CrateRoot));
        }
        if let Some(Lexed { token, .. }) = self.peek()?
            && (self.name(token)
                || matches!(
                    self.spelling(token.span),
                    "self" | "Self" | "super" | "crate"
                ))
        {
            self.take()?;
            return Ok(self.arena.push(token.span, Syntax::Name));
        }
        Err(self.error("expected path segment")?)
    }

    fn path(&mut self) -> Result<NodeId> {
        self.path_in(generics::PathMode::Expression)
    }

    fn is_literal_token(&self, token: Token) -> bool {
        let spelling = if token.kind == Kind::Identifier {
            self.spelling(token.span)
        } else {
            ""
        };
        literal::is_literal_kind(token.kind, spelling)
    }

    fn literal(&mut self) -> Result<Option<NodeId>> {
        let Some(lexed) = self.peek()? else {
            return Ok(None);
        };
        self.literal_at(lexed)
    }

    fn literal_at(&mut self, lexed: Lexed) -> Result<Option<NodeId>> {
        if CRATE_MODE {
            let token = lexed.token;
            if !self.is_literal_token(token) {
                return Ok(None);
            }
            self.take()?;
            let node = self.arena.push(
                token.span,
                Syntax::DeferredLiteral(token.kind, lexed.suffix_start),
            );
            if !CLASSIFIED || self.macro_events.is_some() {
                self.deferred.push(node);
            }
            return Ok(Some(node));
        }
        let Some(id) = self.arena.literals.decode(self.source, lexed)? else {
            return Ok(None);
        };
        let span = self.take()?;
        Ok(Some(self.arena.push(span, Syntax::Literal(id))))
    }
}
