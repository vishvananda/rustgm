use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

use crate::lexer::{Kind, Lexed};
use crate::source::{Diagnostic, Source, Span};
use crate::token_tree::Style;

use super::{Delimiter, Group, Literal, Node, Tree, spacing};

struct Doc<'a> {
    text: &'a str,
    inner: bool,
    block: bool,
}

impl Doc<'_> {
    fn tokens(self, span: u32, out: &mut Vec<Tree>) {
        let Self { text, inner, block } = self;
        out.push(Tree::punct(
            b'#',
            false,
            span,
            spacing::DOC | if block { spacing::BLOCK } else { 0 },
        ));
        if inner {
            out.push(Tree::punct(b'!', false, span, 0));
        }
        let mut escaped = String::new();
        for ch in text.chars() {
            match ch {
                '\'' => escaped.push(ch),
                _ => escaped.extend(ch.escape_debug()),
            }
        }
        let stream = vec![
            Tree::ident("doc", false, span, 0),
            Tree::punct(b'=', false, span, 0),
            Tree {
                kind: Node::Literal(Box::new(Literal {
                    kind: 4,
                    hashes: 0,
                    symbol: escaped.into(),
                    suffix: None,
                })),
                span,
                spacing: 0,
            },
        ];
        out.push(Tree::group(Delimiter::Bracket, span, span, span, stream, 0));
    }
}

impl Tree {
    fn punct(ch: u8, joint: bool, span: u32, spacing: u8) -> Self {
        Self {
            kind: Node::Punct(ch, joint),
            span,
            spacing,
        }
    }

    fn ident(name: &str, raw: bool, span: u32, spacing: u8) -> Self {
        // NFC is the spelling exposed by rustc even if the source span
        // covers the original decomposed identifier.
        let name = if is_nfc_quick(name.chars()) == IsNormalized::Yes {
            name.into()
        } else {
            name.nfc().collect::<String>().into_boxed_str()
        };
        Self {
            kind: Node::Ident(name, raw),
            span,
            spacing,
        }
    }

    pub(crate) fn group(
        delimiter: Delimiter,
        open: u32,
        close: u32,
        span: u32,
        stream: Vec<Tree>,
        spacing: u8,
    ) -> Self {
        Self {
            kind: Node::Group(
                delimiter,
                Box::new(Group {
                    open,
                    close,
                    stream,
                    capture: None,
                }),
            ),
            span,
            spacing,
        }
    }
}

pub(crate) fn literal(kind: Kind, text: &str, boundary: usize) -> Option<Literal> {
    let (kind, prefix) = match kind {
        Kind::Byte => (0, 2),
        Kind::Character => (1, 1),
        Kind::Integer => (2, 0),
        Kind::Float => (3, 0),
        Kind::String => (4, 1),
        Kind::RawString => (5, 1),
        Kind::ByteString => (6, 2),
        Kind::RawByteString => (7, 2),
        Kind::CString => (8, 2),
        Kind::RawCString => (9, 2),
        _ => return None,
    };
    let (head, suffix) = text.split_at_checked(boundary)?;
    let (symbol, hashes) = if matches!(kind, 2 | 3) {
        (head, 0)
    } else {
        let hashes = if matches!(kind, 5 | 7 | 9) {
            head.as_bytes()[prefix..]
                .iter()
                .take_while(|&&byte| byte == b'#')
                .count()
        } else {
            0
        };
        let open = prefix + hashes + usize::from(matches!(kind, 5 | 7 | 9));
        (
            head.get(open..head.len().checked_sub(hashes + 1)?)?,
            u8::try_from(hashes).ok()?,
        )
    };
    Some(Literal {
        kind,
        hashes,
        symbol: symbol.into(),
        suffix: (!suffix.is_empty()).then(|| suffix.into()),
    })
}

fn is_punct(token: Lexed, source: &Source) -> bool {
    token.token.kind == Kind::Punctuation
        && !matches!(
            source.spelling(token.token.span),
            "(" | "{" | "[" | ")" | "}" | "]"
        )
}

pub(crate) fn read_tokens(
    source: &Source,
    mut tokens: impl Iterator<Item = Result<Lexed, Diagnostic>>,
    mut locate: impl FnMut(Span) -> u32,
) -> Result<Vec<Tree>, Diagnostic> {
    let mut reader = TokenReader::new(source);
    let mut current = tokens.next().transpose()?;
    while let Some(token) = current {
        current = tokens.next().transpose()?;
        let next = current
            .map(|next| {
                let adjacent = token.token.span.end == next.token.span.start;
                (adjacent, adjacent && is_punct(next, source))
            })
            .unwrap_or_default();
        reader.token(token, next, &mut locate)?;
    }
    reader.finish()
}

pub(crate) struct TokenReader<'a> {
    source: &'a Source,
    groups: Vec<(Delimiter, Span, bool, Vec<Tree>)>,
    pub(crate) stream: Vec<Tree>,
}

impl<'a> TokenReader<'a> {
    pub(crate) fn new(source: &'a Source) -> Self {
        Self {
            source,
            groups: Vec::new(),
            stream: Vec::new(),
        }
    }

    pub(crate) fn token(
        &mut self,
        lexed: Lexed,
        (adjacent, joint): (bool, bool),
        locate: &mut impl FnMut(Span) -> u32,
    ) -> Result<(), Diagnostic> {
        let text = self.source.spelling(lexed.token.span);
        let boundary = (lexed.suffix_start - lexed.token.span.start) as usize;
        self.token_with_text(
            lexed.token,
            text,
            boundary,
            false,
            (adjacent, joint),
            locate,
        )
    }

    pub(crate) fn token_with_text(
        &mut self,
        token: crate::lexer::Token,
        text: &str,
        boundary: usize,
        synthetic: bool,
        (adjacent, joint): (bool, bool),
        locate: &mut impl FnMut(Span) -> u32,
    ) -> Result<(), Diagnostic> {
        if token.kind == Kind::Punctuation {
            let delimiter = match text {
                "(" | ")" => Some(Delimiter::Parenthesis),
                "{" | "}" => Some(Delimiter::Brace),
                "[" | "]" => Some(Delimiter::Bracket),
                _ => None,
            };
            if let Some(delimiter) = delimiter {
                return self.delimiter(
                    delimiter,
                    token.span,
                    matches!(text, "(" | "{" | "["),
                    adjacent,
                    locate,
                );
            }
        }
        let flags = if adjacent { spacing::JOINT } else { 0 };
        let span = if token.kind == Kind::Punctuation {
            0
        } else {
            locate(token.span)
        };
        let tree = match token.kind {
            Kind::Identifier | Kind::RawIdentifier | Kind::CrateRoot => Tree::ident(
                text.strip_prefix("r#").unwrap_or(text),
                token.kind == Kind::RawIdentifier,
                span,
                flags,
            ),
            Kind::Lifetime | Kind::RawLifetime => {
                self.stream
                    .push(Tree::punct(b'\'', true, span, spacing::JOINT));
                let raw = token.kind == Kind::RawLifetime;
                Tree::ident(&text[if raw { 3 } else { 1 }..], raw, span, flags)
            }
            Kind::Punctuation => {
                if synthetic {
                    let span = locate(token.span);
                    for (index, ch) in text.bytes().enumerate() {
                        let internal = index + 1 < text.len();
                        self.stream.push(Tree::punct(
                            ch,
                            internal || joint,
                            span,
                            if internal { spacing::JOINT } else { flags },
                        ));
                    }
                } else {
                    for (start, ch) in (token.span.start..token.span.end).zip(text.bytes()) {
                        let span = locate(Span {
                            start,
                            end: start + 1,
                        });
                        let internal = start + 1 < token.span.end;
                        self.stream.push(Tree::punct(
                            ch,
                            internal || joint,
                            span,
                            if internal { spacing::JOINT } else { flags },
                        ));
                    }
                }
                return Ok(());
            }
            other => {
                if let Some((style, body)) = Style::doc(other, token.span) {
                    Doc {
                        text: self.source.spelling(body),
                        inner: style == Style::Inner,
                        block: matches!(other, Kind::InnerBlockDoc | Kind::OuterBlockDoc),
                    }
                    .tokens(span, &mut self.stream);
                    return Ok(());
                }
                let literal = literal(other, text, boundary).ok_or(Diagnostic {
                    offset: token.span.start,
                    message: "invalid procedural macro token",
                })?;
                Tree {
                    kind: Node::Literal(Box::new(literal)),
                    span,
                    spacing: flags,
                }
            }
        };
        self.stream.push(tree);
        Ok(())
    }

    fn delimiter(
        &mut self,
        delimiter: Delimiter,
        span: Span,
        opening: bool,
        adjacent: bool,
        locate: &mut impl FnMut(Span) -> u32,
    ) -> Result<(), Diagnostic> {
        if opening {
            if self.groups.len() == super::MAX_DEPTH {
                return Err(Diagnostic {
                    offset: span.start,
                    message: "procedural macro group nesting limit exceeded",
                });
            }
            self.groups
                .push((delimiter, span, adjacent, std::mem::take(&mut self.stream)));
        } else {
            let Some((kind, open, open_adjacent, parent)) =
                self.groups.pop().filter(|(kind, ..)| *kind == delimiter)
            else {
                return Err(Diagnostic {
                    offset: span.start,
                    message: "unmatched closing delimiter",
                });
            };
            let stream = std::mem::replace(&mut self.stream, parent);
            let open_id = locate(open);
            let close_id = locate(span);
            let entire = locate(Span {
                start: open.start,
                end: span.end,
            });
            let flags =
                (u8::from(adjacent) * spacing::JOINT) | (u8::from(open_adjacent) * spacing::OPEN);
            self.stream
                .push(Tree::group(kind, open_id, close_id, entire, stream, flags));
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<Vec<Tree>, Diagnostic> {
        if let Some((_, span, ..)) = self.groups.first() {
            return Err(Diagnostic {
                offset: span.start,
                message: "unclosed delimiter",
            });
        }
        Ok(self.stream)
    }
}
