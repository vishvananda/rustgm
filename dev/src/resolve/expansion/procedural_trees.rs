//! Token trees between `RustGM`'s classified tokens and the bridge's model.
//!
//! - **Into the bridge:** delimiter pairs become groups; compound punctuation
//!   splits into characters, joint on all but the last; a lifetime becomes a
//!   joint `'` before an identifier; a capture becomes a delimiter-free group
//!   around its own tokens. Every token gets a span handle for its location
//!   and syntax context.
//! - **Out of the bridge:** each tree is spelled once into the expansion
//!   image and classified by the lexer. A run of joint punctuation lexes as
//!   one spelling, so `+` joint before `=` is the token `+=`.
use super::{Error, FileId, Location, Package, SyntaxContextId, location::TokenSources};
use crate::{
    expand::{
        marks::ExpansionId,
        procedural::{
            codec::{Delimiter, Group, Literal, Tree},
            literals,
        },
        registry::Registry,
        stream::{OriginKind, Stream},
        stringify::Sources as _,
    },
    lex::{
        Lexer,
        token::{Kind, Punctuation, Token},
    },
    support::edition::Edition,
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
}

/// The compilation's span table.
#[derive(Default)]
pub(super) struct Spans {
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

struct Open {
    delimiter: Delimiter,
    opening: u32,
    trees: Vec<Tree>,
}

/// Converts one file's tokens, keeping open groups on a stack.
struct Converter<'a> {
    package: &'a Package,
    captures: &'a Registry,
    spans: &'a mut Spans,
    file: FileId,
    depth: usize,
    stack: Vec<Open>,
    trees: Vec<Tree>,
}
impl Converter<'_> {
    fn error(&self, token: Token, message: &str) -> Error {
        Error::at(self.file, token.start, message)
    }
    fn row(&mut self, token: Token) -> Result<u32, Error> {
        let context = self.package.syntax_context(self.file, token.start)?;
        self.spans
            .push(SpanRow {
                location: Location {
                    file: self.file,
                    span: Span {
                        start: token.start,
                        end: token.end,
                    },
                },
                context,
                edition: None,
            })
            .map_err(|message| self.error(token, message))
    }
    fn out(&mut self) -> &mut Vec<Tree> {
        self.stack
            .last_mut()
            .map_or(&mut self.trees, |open| &mut open.trees)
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
                self.stack.push(Open {
                    delimiter,
                    opening,
                    trees: Vec::new(),
                });
            }
            Kind::Punctuation(
                Punctuation::CloseParen | Punctuation::CloseBrace | Punctuation::CloseBracket,
            ) => self.close(token)?,
            Kind::Punctuation(_) => {
                let span = self.row(token)?;
                let sources = TokenSources {
                    package: self.package,
                    captures: self.captures,
                };
                let last = sources
                    .joint(self.file, token)
                    .map_err(|e| self.error(token, e.message))?;
                let count = spelling.len();
                for (index, ch) in spelling.bytes().enumerate() {
                    self.out().push(Tree::Punct {
                        ch,
                        joint: index + 1 < count || last,
                        span,
                    });
                }
            }
            Kind::Identifier | Kind::RawIdentifier => {
                let span = self.row(token)?;
                self.out().push(Tree::Ident {
                    symbol: spelling.trim_start_matches("r#").to_owned(),
                    raw: token.kind == Kind::RawIdentifier,
                    span,
                });
            }
            Kind::Lifetime | Kind::RawLifetime => {
                let span = self.row(token)?;
                let name = &spelling[1..];
                self.out().push(Tree::Punct {
                    ch: b'\'',
                    joint: true,
                    span,
                });
                self.out().push(Tree::Ident {
                    symbol: name.trim_start_matches("r#").to_owned(),
                    raw: name.starts_with("r#"),
                    span,
                });
            }
            Kind::Interpolated(capture) => self.capture(token, capture)?,
            Kind::CrateRoot(_) => {
                return Err(self.error(token, "procedural input with `$crate` is not implemented"));
            }
            kind => {
                let (kind, symbol, suffix) = literals::parts(kind, spelling).ok_or_else(|| {
                    self.error(token, "procedural input token has no bridge form")
                })?;
                let span = self.row(token)?;
                self.out().push(Tree::Literal(Literal {
                    kind,
                    symbol: symbol.to_owned(),
                    suffix: suffix.map(str::to_owned),
                    span,
                }));
            }
        }
        Ok(())
    }
    /// A capture: a delimiter-free group around its own tokens.
    fn capture(
        &mut self,
        token: Token,
        capture: crate::lex::token::ExpansionId,
    ) -> Result<(), Error> {
        let span = self.row(token)?;
        let (inner, held) = self
            .captures
            .tokens(capture)
            .map_err(|e| self.error(token, e.message))?;
        let stream = input(
            self.package,
            self.captures,
            self.spans,
            inner,
            held,
            self.depth + 1,
        )?;
        self.out().push(Tree::Group(Group {
            delimiter: Delimiter::None,
            open: span,
            close: span,
            entire: span,
            stream,
        }));
        Ok(())
    }
    fn close(&mut self, token: Token) -> Result<(), Error> {
        let close = self.row(token)?;
        let open = self
            .stack
            .pop()
            .ok_or_else(|| self.error(token, "procedural input has an unbalanced delimiter"))?;
        let entire =
            join(self.spans, open.opening, close).map_err(|message| self.error(token, message))?;
        self.out().push(Tree::Group(Group {
            delimiter: open.delimiter,
            open: open.opening,
            close,
            entire,
            stream: open.trees,
        }));
        Ok(())
    }
}

/// The bridge's trees for classified tokens of `file`.
pub(super) fn input(
    package: &Package,
    captures: &Registry,
    spans: &mut Spans,
    file: FileId,
    tokens: &[Token],
    depth: usize,
) -> Result<Vec<Tree>, Error> {
    if depth > crate::expand::procedural::codec::MAX_DEPTH {
        return Err(Error::at(file, 0, "procedural input nests too deeply"));
    }
    let mut converter = Converter {
        package,
        captures,
        spans,
        file,
        depth,
        stack: Vec::new(),
        trees: Vec::new(),
    };
    for &token in tokens {
        converter.token(token)?;
    }
    if converter.stack.is_empty() {
        Ok(converter.trees)
    } else {
        Err(Error::at(
            file,
            0,
            "procedural input has an unclosed delimiter",
        ))
    }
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
        ..a
    })
}

/// One spelled token waiting for its classification.
struct Piece {
    spelling: String,
    span: u32,
    joint: bool,
}

/// The expansion image for the host's output trees.
pub(super) fn output(
    trees: &[Tree],
    spans: &Spans,
    introduction: ExpansionId,
) -> Result<Stream, &'static str> {
    let mut stream = Stream::default();
    let mut pieces = Vec::new();
    spell(trees, &mut pieces, 0)?;
    let mut index = 0;
    while index < pieces.len() {
        // A joint run lexes as one spelling: its tokens are the longest
        // punctuation matches.
        let mut end = index + 1;
        let mut text = pieces[index].spelling.clone();
        while pieces[end - 1].joint && end < pieces.len() && punctuation_piece(&pieces[end - 1]) {
            text.push_str(&pieces[end].spelling);
            end += 1;
        }
        let mut lexer = Lexer::new(&text).map_err(|e| e.message)?;
        let mut starts = Vec::with_capacity(end - index);
        let mut at = 0;
        for piece in &pieces[index..end] {
            starts.push(at);
            at += piece.spelling.len();
        }
        while let Some(token) = lexer.next_token().map_err(|e| e.message)? {
            match token.kind {
                Kind::Whitespace => continue,
                Kind::LineComment
                | Kind::BlockComment
                | Kind::OuterLineDoc
                | Kind::InnerLineDoc
                | Kind::OuterBlockDoc
                | Kind::InnerBlockDoc => {
                    return Err("procedural output punctuation spells a comment");
                }
                _ => {}
            }
            let first = starts.partition_point(|&start| start <= token.start as usize) - 1;
            let last = starts.partition_point(|&start| start < token.end as usize) - 1;
            let piece = &pieces[index + first];
            let row = spans.get(piece.span)?;
            let spelling = &text[token.start as usize..token.end as usize];
            stream
                .procedural_token(
                    token.kind,
                    spelling,
                    row.location,
                    row.context,
                    if row.edition.is_some() {
                        introduction
                    } else {
                        ExpansionId(0)
                    },
                    row.edition
                        .map_or(OriginKind::Copied, OriginKind::Synthetic),
                    pieces[index + last].joint,
                )
                .map_err(|e| e.message)?;
        }
        index = end;
    }
    Ok(stream)
}

fn punctuation_piece(piece: &Piece) -> bool {
    piece.spelling.len() == 1
        && piece
            .spelling
            .bytes()
            .all(|byte| byte.is_ascii_punctuation())
}

fn spell(trees: &[Tree], pieces: &mut Vec<Piece>, depth: usize) -> Result<(), &'static str> {
    if depth > crate::expand::procedural::codec::MAX_DEPTH {
        return Err("procedural output nests too deeply");
    }
    let mut trees = trees.iter().peekable();
    while let Some(tree) = trees.next() {
        match tree {
            Tree::Group(group) => {
                let (open, close) = match group.delimiter {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Brace => ("{", "}"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::None => {
                        return Err("procedural output with an invisible group is not implemented");
                    }
                };
                pieces.push(Piece {
                    spelling: open.to_owned(),
                    span: group.open,
                    joint: false,
                });
                spell(&group.stream, pieces, depth + 1)?;
                pieces.push(Piece {
                    spelling: close.to_owned(),
                    span: group.close,
                    joint: false,
                });
            }
            Tree::Punct { ch, joint, span } => {
                if !ch.is_ascii_punctuation() {
                    return Err("procedural output has an invalid punctuation character");
                }
                // A joint quote before an identifier is a lifetime.
                if *ch == b'\''
                    && *joint
                    && let Some(Tree::Ident { symbol, raw, .. }) = trees.peek()
                {
                    let raw = if *raw { "r#" } else { "" };
                    pieces.push(Piece {
                        spelling: format!("'{raw}{symbol}"),
                        span: *span,
                        joint: false,
                    });
                    trees.next();
                    continue;
                }
                pieces.push(Piece {
                    spelling: char::from(*ch).to_string(),
                    span: *span,
                    joint: *joint,
                });
            }
            Tree::Ident { symbol, raw, span } => pieces.push(Piece {
                spelling: if *raw {
                    format!("r#{symbol}")
                } else {
                    symbol.clone()
                },
                span: *span,
                joint: false,
            }),
            Tree::Literal(literal) => {
                let spelling = literals::spelling(literal);
                if let Some(positive) = spelling.strip_prefix('-') {
                    pieces.push(Piece {
                        spelling: "-".to_owned(),
                        span: literal.span,
                        joint: true,
                    });
                    pieces.push(Piece {
                        spelling: positive.to_owned(),
                        span: literal.span,
                        joint: false,
                    });
                } else {
                    pieces.push(Piece {
                        spelling,
                        span: literal.span,
                        joint: false,
                    });
                }
            }
        }
    }
    Ok(())
}
