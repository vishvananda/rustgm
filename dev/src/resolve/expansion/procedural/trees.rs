//! `RustGM`'s classified tokens as the bridge's trees, as rustc's server
//! presents its token streams (`rustc_expand/src/proc_macro_server.rs`).
//!
//! - Delimiter pairs become groups. A capture becomes a delimiter-free group
//!   around its own tokens and remembers which capture it is.
//! - Compound punctuation splits into characters, joint on all but the last,
//!   and each character gets its own span. The last is joint only when the
//!   next source token is punctuation (rustc's `Joint`); otherwise an
//!   adjacent token is only recorded in the tree's spacing (`JointHidden`).
//! - A lifetime becomes a joint `'` before an identifier, `_` and `$crate`
//!   become identifiers, and a doc comment becomes `#`, an optional `!` and a
//!   bracket group holding `doc = "…"`.
//! - A capture's group spans the `$name` that `macro_rules` substituted. A
//!   substituted lifetime is a group too; a substituted identifier or token
//!   tree is not.
//!
//! Every tree gets a span handle for its location and syntax context.
use super::super::{Error, FileId, Location, Package, SyntaxContextId, location::TokenSources};
use std::fmt::Write as _;

use crate::{
    expand::{
        procedural::{
            codec::{Comment, Delimiter, Group, Literal, LiteralKind, Spaced, Spacing, Tree},
            literals,
        },
        registry::Registry,
        stream::Site,
        stringify::Sources as _,
    },
    lex::token::{ExpansionId, Kind, Punctuation, Token},
    support::edition::Edition,
    support::hash::HashMap,
    syntax::token_tree::Span,
};

/// The most span handles one compilation hands out.
const MAX_SPANS: usize = 1 << 26;

/// What one span handle stands for.
#[derive(Clone, Copy, Debug)]
pub(super) struct SpanRow {
    pub(super) location: Location,
    pub(super) context: SyntaxContextId,
    /// A span the expansion made carries the macro crate's edition; an input
    /// token's span keeps its own.
    pub(super) edition: Option<Edition>,
    /// The crate a `$crate` input token names.
    pub(super) crate_root: Option<ExpansionId>,
}

/// The compilation's span table.
#[derive(Default)]
pub(in crate::resolve::expansion) struct Spans {
    rows: Vec<SpanRow>,
}
impl Spans {
    pub(super) fn push(&mut self, row: SpanRow) -> Result<u32, &'static str> {
        if self.rows.len() >= MAX_SPANS {
            return Err("procedural macros made too many spans");
        }
        let handle = u32::try_from(self.rows.len()).map_err(|_| "span handle overflows")?;
        self.rows.push(row);
        Ok(handle)
    }
    pub(super) fn get(&self, handle: u32) -> Result<SpanRow, &'static str> {
        self.rows
            .get(handle as usize)
            .copied()
            .ok_or("the host named an unknown span")
    }
}

/// Where each substitution in an installed expansion stands in its macro's
/// definition, by the substituted token's file and generated span.
#[derive(Default)]
pub(in crate::resolve::expansion) struct Sites(HashMap<(FileId, u32), (u32, Location)>);
impl Sites {
    /// Record an expansion's sites; its text begins at `base` in `file`.
    pub(in crate::resolve::expansion) fn record(
        &mut self,
        file: FileId,
        base: u32,
        sites: &[Site],
    ) -> Result<(), &'static str> {
        self.0
            .try_reserve(sites.len())
            .map_err(|_| "substitution sites exceed memory")?;
        for site in sites {
            let shift = |offset: u32| {
                offset
                    .checked_add(base)
                    .ok_or("substitution site overflows")
            };
            self.0.insert(
                (file, shift(site.generated.start)?),
                (shift(site.generated.end)?, site.site),
            );
        }
        Ok(())
    }
    fn at(&self, file: FileId, token: Token) -> Option<Location> {
        self.0
            .get(&(file, token.start))
            .filter(|(end, _)| *end == token.end)
            .map(|&(_, site)| site)
    }
}

/// What every level of one conversion reads.
#[derive(Clone, Copy)]
pub(super) struct Shared<'a> {
    pub(super) package: &'a Package,
    pub(super) registry: &'a Registry,
    pub(super) sites: &'a Sites,
}

/// One open stream: its trees, and whether its last tree is punctuation
/// whose spacing an expansion fixed, so that only the next tree can say
/// whether it is `Joint`.
#[derive(Default)]
struct Level {
    trees: Vec<Spaced>,
    awaiting: bool,
}
impl Level {
    fn push(&mut self, spaced: Spaced, awaiting: bool) {
        if self.awaiting && !matches!(spaced.tree, Tree::Punct { .. }) {
            self.settle();
        }
        self.awaiting = awaiting;
        self.trees.push(spaced);
    }
    /// The last punctuation is followed by no punctuation: `JointHidden`.
    fn settle(&mut self) {
        if let Some(Spaced {
            tree: Tree::Punct { joint, .. },
            ..
        }) = self.trees.last_mut()
        {
            *joint = false;
        }
        self.awaiting = false;
    }
    fn finish(mut self) -> Vec<Spaced> {
        if self.awaiting {
            self.settle();
        }
        self.trees
    }
}

struct Open {
    delimiter: Delimiter,
    opening: u32,
    joint: bool,
    level: Level,
}

/// What converting one invocation's input produced.
pub(super) struct Converted {
    pub(super) trees: Vec<Spaced>,
    /// The captures the input holds, which the output may return whole.
    pub(super) captures: Vec<u32>,
}

/// Converts one file's tokens, keeping open groups on a stack.
struct Converter<'a> {
    package: &'a Package,
    registry: &'a Registry,
    sites: &'a Sites,
    spans: &'a mut Spans,
    captures: &'a mut Vec<u32>,
    file: FileId,
    depth: usize,
    stack: Vec<Open>,
    level: Level,
}
impl Converter<'_> {
    fn error(&self, token: Token, message: &str) -> Error {
        Error::at(self.file, token.start, message)
    }
    fn sources(&self) -> TokenSources<'_> {
        TokenSources {
            package: self.package,
            captures: self.registry,
        }
    }
    fn row(&mut self, token: Token) -> Result<u32, Error> {
        self.row_at(token, token.start, token.end)
    }
    /// The span of the `$name` a substituted token replaced, if it replaced
    /// one. It keeps the token's syntax context.
    fn site(&mut self, token: Token) -> Result<Option<u32>, Error> {
        let Some(location) = self.sites.at(self.file, token) else {
            return Ok(None);
        };
        let context = self.package.syntax_context(self.file, token.start)?;
        self.spans
            .push(SpanRow {
                location,
                context,
                edition: None,
                crate_root: None,
            })
            .map(Some)
            .map_err(|message| self.error(token, message))
    }
    fn row_at(&mut self, token: Token, start: u32, end: u32) -> Result<u32, Error> {
        let context = self.package.syntax_context(self.file, start)?;
        let crate_root = match token.kind {
            Kind::CrateRoot(root) => Some(root),
            _ => None,
        };
        self.spans
            .push(SpanRow {
                location: Location {
                    file: self.file,
                    span: Span { start, end },
                },
                context,
                edition: None,
                crate_root,
            })
            .map_err(|message| self.error(token, message))
    }
    fn joint(&self, token: Token) -> Result<bool, Error> {
        self.sources()
            .joint(self.file, token)
            .map_err(|e| self.error(token, e.message))
    }
    fn push(&mut self, tree: Tree, joint: bool) {
        self.level().push(
            Spaced {
                tree,
                spacing: Spacing {
                    joint,
                    ..Spacing::default()
                },
            },
            false,
        );
    }
    fn level(&mut self) -> &mut Level {
        self.stack
            .last_mut()
            .map_or(&mut self.level, |open| &mut open.level)
    }
    fn token(&mut self, token: Token) -> Result<(), Error> {
        let source = self.package.unit(self.file).source.text();
        let spelling = source
            .get(token.start as usize..token.end as usize)
            .ok_or_else(|| self.error(token, "procedural input token is outside its source"))?;
        match token.kind {
            Kind::Punctuation(
                punctuation @ (Punctuation::OpenParen
                | Punctuation::OpenBrace
                | Punctuation::OpenBracket),
            ) => {
                let delimiter = match punctuation {
                    Punctuation::OpenParen => Delimiter::Parenthesis,
                    Punctuation::OpenBrace => Delimiter::Brace,
                    _ => Delimiter::Bracket,
                };
                let opening = self.row(token)?;
                let joint = self.joint(token)?;
                self.stack.push(Open {
                    delimiter,
                    opening,
                    joint,
                    level: Level::default(),
                });
            }
            Kind::Punctuation(
                Punctuation::CloseParen | Punctuation::CloseBrace | Punctuation::CloseBracket,
            ) => self.close(token)?,
            Kind::Punctuation(Punctuation::Underscore)
            | Kind::Identifier
            | Kind::RawIdentifier
            | Kind::CrateRoot(_) => {
                let span = self.row(token)?;
                let joint = self.joint(token)?;
                let symbol = match token.kind {
                    Kind::CrateRoot(_) => "$crate",
                    _ => spelling.trim_start_matches("r#"),
                };
                self.push(
                    Tree::Ident {
                        symbol: symbol.to_owned(),
                        raw: token.kind == Kind::RawIdentifier,
                        span,
                    },
                    joint,
                );
            }
            Kind::Punctuation(_) => self.punctuation(token, spelling)?,
            Kind::Lifetime | Kind::RawLifetime => self.lifetime(token, spelling)?,
            Kind::Interpolated(capture) => self.capture(token, capture)?,
            Kind::OuterLineDoc | Kind::InnerLineDoc | Kind::OuterBlockDoc | Kind::InnerBlockDoc => {
                let span = self.row(token)?;
                let joint = self.joint(token)?;
                let trees = doc(token.kind, spelling, span, joint)
                    .map_err(|message| self.error(token, message))?;
                for spaced in trees {
                    self.level().push(spaced, false);
                }
            }
            kind => {
                let (kind, symbol, suffix) = literals::parts(kind, spelling).ok_or_else(|| {
                    self.error(token, "procedural input token has no bridge form")
                })?;
                let span = self.row(token)?;
                let joint = self.joint(token)?;
                self.push(
                    Tree::Literal(Literal {
                        kind,
                        symbol: symbol.to_owned(),
                        suffix: suffix.map(str::to_owned),
                        span,
                    }),
                    joint,
                );
            }
        }
        Ok(())
    }
    /// A lifetime: a joint `'` before an identifier. A substituted lifetime
    /// stays in a delimiter-free group, as rustc keeps it.
    fn lifetime(&mut self, token: Token, spelling: &str) -> Result<(), Error> {
        let span = self.row(token)?;
        let joint = self.joint(token)?;
        let name = &spelling[1..];
        let quote = Tree::Punct {
            ch: b'\'',
            joint: true,
            span,
        };
        let ident = Tree::Ident {
            symbol: name.trim_start_matches("r#").to_owned(),
            raw: name.starts_with("r#"),
            span,
        };
        if let Some(site) = self.site(token)? {
            let quote = Spaced {
                tree: quote,
                spacing: Spacing {
                    joint: true,
                    ..Spacing::default()
                },
            };
            let ident = Spaced {
                tree: ident,
                spacing: Spacing::default(),
            };
            self.level().push(
                Spaced {
                    tree: Tree::Group(Group {
                        delimiter: Delimiter::None,
                        open: site,
                        close: site,
                        entire: site,
                        stream: vec![quote, ident],
                    }),
                    spacing: Spacing::default(),
                },
                false,
            );
        } else {
            self.push(quote, true);
            self.push(ident, joint);
        }
        Ok(())
    }
    /// One character per tree, each with its own span when the token's span
    /// is its spelling, as rustc splits operators.
    fn punctuation(&mut self, token: Token, spelling: &str) -> Result<(), Error> {
        let joint = self.joint(token)?;
        let follows = self
            .sources()
            .punctuation_follows(self.file, token)
            .map_err(|e| self.error(token, e.message))?;
        let count = spelling.len();
        let split = (token.end - token.start) as usize == count;
        let whole = self.row(token)?;
        for (index, ch) in spelling.bytes().enumerate() {
            let span = if split && count > 1 {
                let start = token.start + u32::try_from(index).unwrap_or(0);
                self.row_at(token, start, start + 1)?
            } else {
                whole
            };
            let last = index + 1 == count;
            let bridge = !last || (joint && follows.unwrap_or(true));
            self.level().push(
                Spaced {
                    tree: Tree::Punct {
                        ch,
                        joint: bridge,
                        span,
                    },
                    spacing: Spacing {
                        joint: !last || joint,
                        ..Spacing::default()
                    },
                },
                last && joint && follows.is_none(),
            );
        }
        Ok(())
    }
    /// A capture: a delimiter-free group around its own tokens. A capture
    /// that holds only another capture is that capture, as rustc collapses
    /// nested fragments of one kind.
    fn capture(&mut self, token: Token, mut capture: ExpansionId) -> Result<(), Error> {
        let span = match self.site(token)? {
            Some(site) => site,
            None => self.row(token)?,
        };
        let (mut inner, mut held) = self
            .registry
            .tokens(capture)
            .map_err(|e| self.error(token, e.message))?;
        while let [
            Token {
                kind: Kind::Interpolated(nested),
                ..
            },
        ] = held
        {
            capture = *nested;
            (inner, held) = self
                .registry
                .tokens(capture)
                .map_err(|e| self.error(token, e.message))?;
        }
        let shared = Shared {
            package: self.package,
            registry: self.registry,
            sites: self.sites,
        };
        let stream = input(
            shared,
            self.spans,
            self.captures,
            (inner, held),
            self.depth + 1,
        )?;
        self.captures.push(capture.get());
        self.level().push(
            Spaced {
                tree: Tree::Group(Group {
                    delimiter: Delimiter::None,
                    open: span,
                    close: span,
                    entire: span,
                    stream,
                }),
                spacing: Spacing {
                    capture: Some(capture.get()),
                    ..Spacing::default()
                },
            },
            false,
        );
        Ok(())
    }
    fn close(&mut self, token: Token) -> Result<(), Error> {
        let close = self.row(token)?;
        let joint = self.joint(token)?;
        let open = self
            .stack
            .pop()
            .ok_or_else(|| self.error(token, "procedural input has an unbalanced delimiter"))?;
        let entire =
            join(self.spans, open.opening, close).map_err(|message| self.error(token, message))?;
        self.level().push(
            Spaced {
                tree: Tree::Group(Group {
                    delimiter: open.delimiter,
                    open: open.opening,
                    close,
                    entire,
                    stream: open.level.finish(),
                }),
                spacing: Spacing {
                    joint,
                    open: open.joint,
                    ..Spacing::default()
                },
            },
            false,
        );
        Ok(())
    }
}

/// The bridge's trees for one invocation's classified tokens of `file`.
pub(super) fn invocation(
    shared: Shared<'_>,
    spans: &mut Spans,
    file: FileId,
    tokens: &[Token],
) -> Result<Converted, Error> {
    let mut captures = Vec::new();
    let trees = input(shared, spans, &mut captures, (file, tokens), 0)?;
    captures.sort_unstable();
    captures.dedup();
    Ok(Converted { trees, captures })
}

fn input(
    Shared {
        package,
        registry,
        sites,
    }: Shared<'_>,
    spans: &mut Spans,
    captures: &mut Vec<u32>,
    (file, tokens): (FileId, &[Token]),
    depth: usize,
) -> Result<Vec<Spaced>, Error> {
    if depth > crate::expand::procedural::codec::MAX_DEPTH {
        return Err(Error::at(file, 0, "procedural input nests too deeply"));
    }
    let mut converter = Converter {
        package,
        registry,
        sites,
        spans,
        captures,
        file,
        depth,
        stack: Vec::new(),
        level: Level::default(),
    };
    for &token in tokens {
        converter.token(token)?;
    }
    if converter.stack.is_empty() {
        Ok(converter.level.finish())
    } else {
        Err(Error::at(
            file,
            0,
            "procedural input has an unclosed delimiter",
        ))
    }
}

/// rustc's trees for a doc comment: `#`, `!` for an inner comment, and a
/// bracket group holding `doc = "…"` with the text escaped as
/// `char::escape_debug` escapes it. The `#` records the comment's form, so
/// that a stream kept whole prints and re-enters as the comment.
pub(super) fn doc(
    kind: Kind,
    spelling: &str,
    span: u32,
    joint: bool,
) -> Result<Vec<Spaced>, &'static str> {
    let (inner, block) = match kind {
        Kind::OuterLineDoc => (false, false),
        Kind::InnerLineDoc => (true, false),
        Kind::OuterBlockDoc => (false, true),
        _ => (true, true),
    };
    let body = spelling.get(3..).ok_or("doc comment is too short")?;
    let body = if block {
        body.strip_suffix("*/")
            .ok_or("block doc comment is unterminated")?
    } else {
        body
    };
    let punct = |ch| Tree::Punct {
        ch,
        joint: false,
        span,
    };
    let mut trees = vec![Spaced {
        tree: punct(b'#'),
        spacing: Spacing {
            doc: Some(if block { Comment::Block } else { Comment::Line }),
            ..Spacing::default()
        },
    }];
    if inner {
        trees.push(Spaced::new(punct(b'!')));
    }
    trees.push(Spaced {
        tree: Tree::Group(Group {
            delimiter: Delimiter::Bracket,
            open: span,
            close: span,
            entire: span,
            stream: vec![
                Spaced::new(Tree::Ident {
                    symbol: "doc".to_owned(),
                    raw: false,
                    span,
                }),
                Spaced::new(punct(b'=')),
                Spaced::new(Tree::Literal(Literal {
                    kind: LiteralKind::Str,
                    symbol: escape(body)?,
                    suffix: None,
                    span,
                })),
            ],
        }),
        spacing: Spacing {
            joint,
            ..Spacing::default()
        },
    });
    Ok(trees)
}

/// `char::escape_debug` over doc text. Its rules for other characters read
/// Unicode properties that `RustGM` does not yet carry.
fn escape(text: &str) -> Result<String, &'static str> {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\'' => escaped.push_str("\\'"),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\t' => escaped.push_str("\\t"),
            '\r' => escaped.push_str("\\r"),
            '\0' => escaped.push_str("\\0"),
            ' '..='~' => escaped.push(ch),
            _ if ch.is_ascii() => {
                write!(escaped, "\\u{{{:x}}}", u32::from(ch))
                    .map_err(|_| "doc comment text does not format")?;
            }
            _ => return Err("non-ASCII doc comment text in procedural input is not implemented"),
        }
    }
    Ok(escaped)
}

/// The text `escape` produced, as the doc comment's body.
pub(super) fn unescape(text: &str) -> Option<String> {
    let mut body = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            body.push(ch);
            continue;
        }
        body.push(match chars.next()? {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '0' => '\0',
            'u' => {
                let rest = chars.as_str().strip_prefix('{')?;
                let close = rest.find('}')?;
                let value = u32::from_str_radix(&rest[..close], 16).ok()?;
                chars = rest[close + 1..].chars();
                char::from_u32(value)?
            }
            other @ ('"' | '\'' | '\\') => other,
            _ => return None,
        });
    }
    Some(body)
}

/// The span covering `first` through `last`, when one file holds both.
pub(super) fn join(spans: &mut Spans, first: u32, last: u32) -> Result<u32, &'static str> {
    let (a, b) = (spans.get(first)?, spans.get(last)?);
    if a.location.file != b.location.file {
        return Ok(first);
    }
    spans.push(SpanRow {
        location: Location {
            file: a.location.file,
            span: Span {
                start: a.location.span.start.min(b.location.span.start),
                end: a.location.span.end.max(b.location.span.end),
            },
        },
        crate_root: None,
        ..a
    })
}
