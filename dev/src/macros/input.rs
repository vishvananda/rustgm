use std::ops::Range;

use crate::lexer::{Kind, Lexed, Token};
use crate::parser::{
    FragmentKind, FragmentScratch, OpaqueFragments, ParsedFragment, parse_fragment,
};
use crate::source::{Diagnostic, Missing, Offset, Source, Span, Spelling};
use crate::syntax::{Arena, Relocation};
use crate::token_tree::{Forest, Style, TreeKind};

use super::{Position, Result};

#[derive(Clone, Copy, Eq, PartialEq)]
#[repr(u8)]
enum Form {
    Plain,
    Open,
    Close,
    DocHash,
    DocBang,
    DocOpen,
    DocName,
    DocEq,
    DocRaw,
    DocClose,
}

#[derive(Clone, Copy)]
pub(crate) struct InputToken {
    pub(crate) origin: Span,
    // Openers store the index past the group, ordinary leaves the suffix
    // boundary, and synthetic leaves the corresponding document index.
    data: u32,
    pub(crate) kind: Kind,
    form: Form,
}

impl InputToken {
    pub(crate) fn opaque(self) -> Option<u32> {
        (self.kind == Kind::OpaqueFragment).then_some(self.data)
    }
    fn plain(lexed: Lexed) -> Self {
        Self {
            origin: lexed.token.span,
            data: lexed.suffix_start,
            kind: lexed.token.kind,
            form: Form::Plain,
        }
    }

    fn delimiter(span: Span, form: Form) -> Self {
        Self {
            origin: span,
            data: span.end,
            kind: Kind::Punctuation,
            form,
        }
    }

    pub(crate) fn is_generated(self) -> bool {
        !matches!(self.form, Form::Plain | Form::Open | Form::Close)
    }

    pub(super) fn is_close(self) -> bool {
        matches!(self.form, Form::Close | Form::DocClose)
    }

    pub(crate) fn lexed(self, offset: u8) -> Lexed {
        let mut span = self.origin;
        span.start += u32::from(offset);
        Lexed {
            token: Token {
                span,
                kind: self.kind,
            },
            suffix_start: if self.form == Form::Plain {
                self.data
            } else {
                span.end
            },
        }
    }

    pub(super) fn spelling(self, source: &Source, offset: u8) -> &str {
        match self.form {
            Form::Plain | Form::Open | Form::Close => {
                source.spelling(self.lexed(offset).token.span)
            }
            Form::DocHash => "#",
            Form::DocBang => "!",
            Form::DocOpen => "[",
            Form::DocName => "doc",
            Form::DocEq => "=",
            Form::DocRaw => "", // Raw document spelling is streamed separately.
            Form::DocClose => "]",
        }
    }
}

#[derive(Clone, Copy)]
struct Doc {
    body: Span,
    kind: Kind,
    hashes: u32,
    end: u32,
}

impl Doc {
    fn start(self) -> u32 {
        self.end
            - 6
            - u32::from(matches!(
                self.kind,
                Kind::InnerLineDoc | Kind::InnerBlockDoc
            ))
    }

    fn matches(self, source: &Source, pattern: &str) -> bool {
        let body = source.spelling(self.body);
        let n = self.hashes as usize;
        let bytes = pattern.as_bytes();
        bytes.len() == body.len() + 2 * n + 3
            && bytes[0] == b'r'
            && bytes[1..=n].iter().all(|&b| b == b'#')
            && bytes[1 + n] == b'"'
            && &bytes[n + 2..n + 2 + body.len()] == body.as_bytes()
            && bytes[n + 2 + body.len()] == b'"'
            && bytes[n + 3 + body.len()..].iter().all(|&b| b == b'#')
    }

    fn write(self, source: &Source, out: &mut String) {
        out.push('r');
        for _ in 0..self.hashes {
            out.push('#');
        }
        out.push('"');
        out.push_str(source.spelling(self.body));
        out.push('"');
        for _ in 0..self.hashes {
            out.push('#');
        }
    }
}

pub(crate) struct Input {
    pub(super) tokens: Vec<InputToken>,
    docs: Vec<Doc>,
    eof: Offset,
    end: Position,
}

impl Input {
    pub(crate) fn collect(source: &Source, forest: &Forest, range: Range<u32>) -> Result<Self> {
        let outer = forest.nodes[range.start as usize].span;
        let mut input = Self {
            tokens: Vec::with_capacity(range.len() - 1),
            docs: Vec::new(),
            eof: outer.end - 1,
            end: Position::new(0),
        };
        let mut open = Vec::new();
        for id in range.start + 1..range.end {
            while let Some(&(end, index, span)) = open.last() {
                if id != end {
                    break;
                }
                input.close(index, span)?;
                open.pop();
            }
            let tree = &forest.nodes[id as usize];
            match tree.kind {
                TreeKind::Group(_) => {
                    let index = input.tokens.len();
                    open.push((tree.after(id), index, tree.span));
                    input.tokens.push(InputToken::delimiter(
                        Span {
                            start: tree.span.start,
                            end: tree.span.start + 1,
                        },
                        Form::Open,
                    ));
                }
                TreeKind::Leaf(kind) => {
                    if let Some((style, body)) = tree.doc() {
                        input.doc(source, style, kind, tree.span, body)?;
                    } else {
                        let lexed = tree.lexed().ok_or(Diagnostic {
                            offset: tree.span.start,
                            message: "expected a macro input leaf",
                        })?;
                        input.tokens.push(InputToken::plain(lexed));
                    }
                }
            }
        }
        for (_, index, span) in open.into_iter().rev() {
            input.close(index, span)?;
        }
        input.end = Position::new(input.token_count()?);
        Ok(input)
    }

    fn token_count(&self) -> Result<u32> {
        u32::try_from(self.tokens.len()).map_err(|_| Diagnostic {
            offset: self.eof,
            message: "macro input token limit exceeded",
        })
    }

    fn close(&mut self, index: usize, span: Span) -> Result<()> {
        self.tokens.push(InputToken::delimiter(
            Span {
                start: span.end - 1,
                end: span.end,
            },
            Form::Close,
        ));
        self.tokens[index].data = self.token_count()?;
        Ok(())
    }

    fn doc(
        &mut self,
        source: &Source,
        style: Style,
        kind: Kind,
        origin: Span,
        body: Span,
    ) -> Result<()> {
        let inner = style == Style::Inner;
        let overflow = || Diagnostic {
            offset: origin.start,
            message: "macro input token limit exceeded",
        };
        let end = self
            .token_count()?
            .checked_add(6 + u32::from(inner))
            .ok_or_else(overflow)?;
        let bytes = source.spelling(body).as_bytes();
        let mut hashes = 0;
        let mut run = None;
        for &b in bytes {
            match (b, run) {
                (b'"', _) => {
                    hashes = hashes.max(1);
                    run = Some(1);
                }
                (b'#', Some(n)) => {
                    hashes = hashes.max(n + 1);
                    run = Some(n + 1);
                }
                _ => run = None,
            }
        }
        let doc = u32::try_from(self.docs.len()).map_err(|_| overflow())?;
        self.docs.push(Doc {
            body,
            kind,
            hashes,
            end,
        });
        for (form, kind) in [
            (Form::DocHash, Kind::Punctuation),
            (Form::DocBang, Kind::Punctuation),
            (Form::DocOpen, Kind::Punctuation),
            (Form::DocName, Kind::Identifier),
            (Form::DocEq, Kind::Punctuation),
            (Form::DocRaw, Kind::RawString),
            (Form::DocClose, Kind::Punctuation),
        ] {
            if form != Form::DocBang || inner {
                self.tokens.push(InputToken {
                    origin,
                    data: if form == Form::DocOpen { end } else { doc },
                    kind,
                    form,
                });
            }
        }
        Ok(())
    }

    pub(super) fn end(&self) -> Position {
        self.end
    }

    pub(crate) fn token(&self, position: Position) -> Option<InputToken> {
        self.tokens.get(position.index as usize).copied()
    }

    pub(crate) fn capture_span(&self, start: Position, end: Position) -> Span {
        let start_offset = self.offset(start);
        let end_offset = if start == end || end.byte != 0 {
            self.offset(end)
        } else {
            self.tokens[end.index as usize - 1].origin.end
        };
        Span {
            start: start_offset,
            end: end_offset,
        }
    }

    pub(super) fn offset(&self, position: Position) -> Offset {
        self.token(position).map_or(self.eof, |token| {
            token.origin.start + u32::from(position.byte)
        })
    }

    fn required_token(&self, position: Position) -> Result<InputToken> {
        self.token(position).ok_or(Diagnostic {
            offset: self.eof,
            message: "expected macro input token",
        })
    }

    pub(super) fn matches(&self, source: &Source, position: Position, pattern: &str) -> bool {
        let Some(token) = self.token(position) else {
            return false;
        };
        if token.form == Form::DocRaw {
            self.docs[token.data as usize].matches(source, pattern)
        } else {
            token.spelling(source, position.byte) == pattern
        }
    }

    pub(super) fn next_tree(&self, position: Position) -> Result<Position> {
        let token = self.required_token(position)?;
        if matches!(token.form, Form::Open | Form::DocOpen) {
            Ok(Position::new(token.data))
        } else {
            Ok(Position::new(position.index + 1))
        }
    }

    pub(crate) fn token_spelling<'a>(
        &self,
        source: &'a Source,
        position: Position,
        out: &'a mut String,
    ) -> std::result::Result<&'a str, Missing> {
        let token = self
            .token(position)
            .ok_or(Missing("captured macro token"))?;
        if token.form == Form::DocRaw {
            self.docs[token.data as usize].write(source, out);
            Ok(out)
        } else {
            Ok(token.spelling(source, position.byte))
        }
    }

    pub(super) fn write_token(
        &self,
        source: &Source,
        position: Position,
        out: &mut String,
    ) -> Result<()> {
        let token = self.required_token(position)?;
        if token.form == Form::DocRaw {
            self.docs[token.data as usize].write(source, out);
        } else {
            out.push_str(token.spelling(source, position.byte));
        }
        Ok(())
    }

    pub(super) fn parse(
        &self,
        source: &Source,
        start: Position,
        kind: FragmentKind,
        arena: &mut Arena,
        scratch: &mut FragmentScratch,
        opaque: Option<&dyn OpaqueFragments>,
    ) -> Result<(Position, ParsedFragment, Option<SpellingImage>)> {
        let first = self.required_token(start)?;
        // A doc piece cannot begin `pub`, so visibility consumes no spelling.
        if first.is_generated() && first.form != Form::DocHash && kind != FragmentKind::Vis {
            return self.parse_generated(source, start, kind, arena, scratch, opaque);
        }
        let mut tokens = Classified::new(self, start, None);
        let (syntax, next) = parse_fragment(
            Spelling::Physical(source),
            &mut tokens,
            kind,
            arena,
            scratch,
            self.offset(start),
            self.eof,
            opaque,
        )?;
        Ok((tokens.position(next)?, syntax, None))
    }

    fn parse_generated(
        &self,
        source: &Source,
        start: Position,
        kind: FragmentKind,
        arena: &mut Arena,
        scratch: &mut FragmentScratch,
        opaque: Option<&dyn OpaqueFragments>,
    ) -> Result<(Position, ParsedFragment, Option<SpellingImage>)> {
        let first = self.required_token(start)?;
        let end = if first.form == Form::DocOpen {
            first.data
        } else {
            self.docs[first.data as usize].end
        };
        let mut text = String::new();
        let mut token_ends = [0; 6];
        let limit = || Diagnostic {
            offset: first.origin.start,
            message: "macro fragment spelling limit exceeded",
        };
        for index in start.index..end {
            self.write_token(source, Position::new(index), &mut text)?;
            *token_ends
                .get_mut((index - start.index) as usize)
                .ok_or_else(limit)? = u32::try_from(text.len()).map_err(|_| limit())?;
            text.push(' ');
        }
        let image = SpellingImage {
            prefix: Source::from_bytes(text.into_bytes()).map_err(|_| limit())?,
            origin: first.origin,
            token_ends,
            count: u8::try_from(end - start.index).map_err(|_| limit())?,
        };
        (source.len() - first.origin.end)
            .checked_add(image.prefix.len())
            .ok_or_else(limit)?;
        let mut tokens = Classified::new(self, start, Some(&image));
        let spelling = image.view(source);
        let (syntax, next) = parse_fragment(
            spelling,
            &mut tokens,
            kind,
            arena,
            scratch,
            0,
            image.project(self.eof),
            opaque,
        )
        .map_err(|mut error| {
            error.offset = spelling
                .physical_span(Span {
                    start: error.offset,
                    end: error.offset,
                })
                .start;
            error
        })?;
        Ok((tokens.position(next)?, syntax, Some(image)))
    }

    pub(super) fn fragment_tokens<'a>(
        &'a self,
        start: Position,
        end: Position,
        image: Option<&'a SpellingImage>,
        relocation: Relocation,
    ) -> FragmentTokens<'a> {
        FragmentTokens {
            tokens: Classified::new(self, start, image),
            end,
            relocation,
        }
    }

    pub(crate) fn capture_spelling<'a>(
        &self,
        source: &'a Source,
        start: Position,
        end: Position,
        out: &'a mut String,
    ) -> std::result::Result<&'a str, Missing> {
        if start == end {
            return Ok("");
        }
        let count = end
            .index
            .checked_add(u32::from(end.byte != 0))
            .ok_or(Missing("macro capture range"))?;
        let tokens = self
            .tokens
            .get(start.index as usize..count as usize)
            .ok_or(Missing("macro capture tokens"))?;
        let next_doc = self.docs.partition_point(|doc| doc.end <= start.index);
        if self
            .docs
            .get(next_doc)
            .is_none_or(|doc| doc.start() >= count)
        {
            let start = self.offset(start);
            let end = if end.byte != 0 {
                self.offset(end)
            } else {
                tokens
                    .last()
                    .ok_or(Missing("macro capture end"))?
                    .origin
                    .end
            };
            return Ok(source.spelling(Span { start, end }));
        }
        for index in start.index..count {
            if index != start.index {
                out.push(' ');
            }
            let position = Position {
                index,
                byte: if index == start.index { start.byte } else { 0 },
            };
            if index == end.index {
                out.push_str(
                    &self
                        .token(position)
                        .ok_or(Missing("macro capture suffix"))?
                        .spelling(source, position.byte)[..usize::from(end.byte - position.byte)],
                );
            } else {
                self.write_token(source, position, out)
                    .map_err(|_| Missing("macro capture token"))?;
            }
        }
        Ok(out)
    }
}

// Only a fragment that starts within generated tokens needs an owned prefix.
// The suffix remains borrowed, so the parser can continue past the attribute.
pub(super) struct SpellingImage {
    prefix: Source,
    origin: Span,
    token_ends: [Offset; 6],
    count: u8,
}

impl SpellingImage {
    fn token_ends(&self) -> &[Offset] {
        &self.token_ends[..usize::from(self.count)]
    }

    pub(super) fn view<'a>(&'a self, source: &'a Source) -> Spelling<'a> {
        Spelling::Projected {
            prefix: &self.prefix,
            source,
            origin: self.origin,
        }
    }

    fn project(&self, offset: Offset) -> Offset {
        self.prefix.len() + (offset - self.origin.end)
    }
}

pub(crate) struct FragmentTokens<'a> {
    tokens: Classified<'a>,
    end: Position,
    relocation: Relocation,
}

impl Iterator for FragmentTokens<'_> {
    type Item = Lexed;

    fn next(&mut self) -> Option<Lexed> {
        let read = self.tokens.read;
        if read.index > self.end.index || read == self.end {
            return None;
        }
        let mut token = self.tokens.next()?;
        if read.index == self.end.index {
            token.token.span.end = token.token.span.start + u32::from(self.end.byte - read.byte);
        }
        token.token.span = self.relocation.span(token.token.span);
        if token.token.kind != Kind::OpaqueFragment {
            token.suffix_start = token
                .token
                .span
                .end
                .min(self.relocation.offset(token.suffix_start));
        }
        Some(token)
    }
}

struct Classified<'a> {
    input: &'a Input,
    prefix: std::slice::Iter<'a, Offset>,
    prefix_start: Offset,
    image: Option<&'a SpellingImage>,
    read: Position,
    // The parser buffers at most three tokens. Its next start position is
    // one of these tokens, possibly with a split punctuation prefix consumed.
    recent: [(Position, Span); 3],
    slot: usize,
}

impl<'a> Classified<'a> {
    fn new(input: &'a Input, start: Position, image: Option<&'a SpellingImage>) -> Self {
        Self {
            input,
            prefix: image.map_or(&[][..], SpellingImage::token_ends).iter(),
            prefix_start: 0,
            image,
            read: start,
            recent: [(start, Span { start: 0, end: 0 }); 3],
            slot: 0,
        }
    }

    fn position(&self, next: Option<Offset>) -> Result<Position> {
        let Some(next) = next else {
            return Ok(self.input.end());
        };
        let (position, span) = self
            .recent
            .iter()
            .find(|(_, span)| (span.start..span.end).contains(&next))
            .ok_or(Diagnostic {
                offset: next,
                message: "macro lookahead outside token range",
            })?;
        let byte = u8::try_from(next - span.start)
            .ok()
            .and_then(|delta| position.byte.checked_add(delta))
            .ok_or(Diagnostic {
                offset: next,
                message: "macro token byte limit exceeded",
            })?;
        Ok(Position { byte, ..*position })
    }
}

impl Iterator for Classified<'_> {
    type Item = Lexed;

    fn next(&mut self) -> Option<Lexed> {
        let position = self.read;
        let token = self.input.token(position)?;
        self.read = Position::new(position.index + 1);
        let lexed = if let Some(&end) = self.prefix.next() {
            let start = self.prefix_start;
            self.prefix_start = end + 1;
            Lexed {
                token: Token {
                    kind: token.kind,
                    span: Span { start, end },
                },
                suffix_start: end,
            }
        } else {
            let mut lexed = if token.form == Form::DocHash {
                let doc = self.input.docs[token.data as usize];
                self.read = Position::new(doc.end);
                Lexed {
                    token: Token {
                        span: token.origin,
                        kind: doc.kind,
                    },
                    suffix_start: token.origin.end,
                }
            } else {
                token.lexed(position.byte)
            };
            if let Some(image) = self.image {
                let span = &mut lexed.token.span;
                *span = Span {
                    start: image.project(span.start),
                    end: image.project(span.end),
                };
                if lexed.token.kind != Kind::OpaqueFragment {
                    lexed.suffix_start = image.project(lexed.suffix_start);
                }
            }
            lexed
        };
        self.recent[self.slot] = (position, lexed.token.span);
        self.slot = (self.slot + 1) % self.recent.len();
        Some(lexed)
    }
}
