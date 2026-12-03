//! The bridge's trees as `RustGM` tokens: an expansion's output, and the
//! text `to_string` prints.
//!
//! Each tree is spelled once and classified by the lexer. A run of joint
//! punctuation lexes as one spelling, so `+` joint before `=` is `+=`, as
//! rustc glues joint tokens when it builds a stream. Spacing comes from the
//! trees' records, never from the spelling's layout.
//!
//! rustc's parser skips the delimiters of a delimiter-free group a macro
//! built (`InvisibleOrigin::ProcMacro`), so its contents re-enter in place. A
//! capture the macro kept whole re-enters as the capture itself, keeping its
//! fragment's grouping, as rustc keeps the invisible group of a `macro_rules`
//! fragment.
use super::super::{Location, Package};
use super::trees::{Spans, unescape};
use crate::{
    expand::{
        marks::ExpansionId,
        procedural::{
            codec::{Comment, Delimiter, Group, Spaced, Tree},
            literals,
        },
        registry::Registry,
        stream::{OriginKind, Stream},
        stringify,
    },
    lex::{
        Lexer,
        token::{Kind, LexError, Punctuation, Token},
    },
    support::source::FileId,
    syntax::token_tree::error,
};

/// How one piece of spelling becomes tokens.
#[derive(Clone, Copy)]
enum Form {
    /// Classified by the lexer.
    Lexed,
    /// A token of this kind, which this spelling does not lex to alone.
    Fixed(Kind),
    /// A capture the macro returned whole.
    Capture(u32),
    /// The contents of a delimiter-free group begin or end.
    Enter,
    Exit,
}

struct Piece {
    spelling: String,
    span: u32,
    /// The next token follows with no space.
    joint: bool,
    /// Joint punctuation, which glues to the punctuation after it.
    glue: bool,
    form: Form,
}
impl Piece {
    fn lexed(spelling: String, span: u32, joint: bool) -> Self {
        Self {
            spelling,
            span,
            joint,
            glue: false,
            form: Form::Lexed,
        }
    }
    fn punctuation(&self) -> bool {
        matches!(self.form, Form::Lexed)
            && self.spelling.len() == 1
            && self
                .spelling
                .bytes()
                .all(|byte| PUNCTUATION.contains(&byte))
    }
}

/// The characters a bridge `Punct` may hold.
const PUNCTUATION: &[u8] = b"=<>!~+-*/%^&|@.,;:#$?'";

/// One classified token, or a group boundary.
enum Event<'a> {
    Token {
        kind: Kind,
        spelling: &'a str,
        span: u32,
        joint: bool,
    },
    Capture {
        capture: u32,
        joint: bool,
    },
    Enter,
    Exit,
}

/// Spells trees into pieces. Output keeps captures whole and gives `$crate`
/// its crate; printing spells both as text.
struct Speller<'a> {
    spans: &'a Spans,
    output: bool,
    pieces: Vec<Piece>,
}
impl Speller<'_> {
    fn trees(&mut self, trees: &[Spaced], depth: usize) -> Result<(), &'static str> {
        if depth > crate::expand::procedural::codec::MAX_DEPTH {
            return Err("procedural output nests too deeply");
        }
        let mut index = 0;
        while index < trees.len() {
            index += self.tree(&trees[index..], depth)?;
        }
        Ok(())
    }
    /// Spells the first tree, and the trees it consumes with it; returns
    /// how many trees it spelled.
    fn tree(&mut self, trees: &[Spaced], depth: usize) -> Result<usize, &'static str> {
        let Some(Spaced { tree, spacing }) = trees.first() else {
            return Ok(0);
        };
        match tree {
            Tree::Group(group) => self.group(group, *spacing, depth)?,
            Tree::Punct { span, .. } if spacing.doc.is_some() => {
                return self.doc(trees, *span);
            }
            Tree::Punct { ch, joint, span } => {
                if !PUNCTUATION.contains(ch) {
                    return Err("procedural output has an invalid punctuation character");
                }
                // A joint quote before an identifier is a lifetime.
                if *ch == b'\''
                    && *joint
                    && let Some(Spaced {
                        tree: Tree::Ident { symbol, raw, .. },
                        spacing,
                    }) = trees.get(1)
                {
                    let raw = if *raw { "r#" } else { "" };
                    self.pieces.push(Piece::lexed(
                        format!("'{raw}{symbol}"),
                        *span,
                        spacing.joint,
                    ));
                    return Ok(2);
                }
                self.pieces.push(Piece {
                    glue: *joint,
                    ..Piece::lexed(char::from(*ch).to_string(), *span, spacing.joint)
                });
            }
            Tree::Ident { symbol, raw, span } if symbol == "$crate" && !raw => {
                let kind = if self.output {
                    Kind::CrateRoot(self.spans.get(*span)?.crate_root.ok_or(
                        "procedural output naming `$crate` outside a `$crate` span is not implemented",
                    )?)
                } else {
                    Kind::Identifier
                };
                self.pieces.push(Piece {
                    form: Form::Fixed(kind),
                    ..Piece::lexed(symbol.clone(), *span, spacing.joint)
                });
            }
            Tree::Ident { symbol, raw, span } => {
                let spelling = if *raw {
                    format!("r#{symbol}")
                } else {
                    symbol.clone()
                };
                self.pieces
                    .push(Piece::lexed(spelling, *span, spacing.joint));
            }
            Tree::Literal(literal) => {
                // rustc splits a negative number into `-` and the literal.
                let spelling = literals::spelling(literal);
                if let Some(positive) = spelling.strip_prefix('-') {
                    self.pieces
                        .push(Piece::lexed("-".to_owned(), literal.span, true));
                    self.pieces.push(Piece::lexed(
                        positive.to_owned(),
                        literal.span,
                        spacing.joint,
                    ));
                } else {
                    self.pieces
                        .push(Piece::lexed(spelling, literal.span, spacing.joint));
                }
            }
        }
        Ok(1)
    }
    fn group(
        &mut self,
        group: &Group,
        spacing: crate::expand::procedural::codec::Spacing,
        depth: usize,
    ) -> Result<(), &'static str> {
        let (open, close) = match group.delimiter {
            Delimiter::Parenthesis => ("(", ")"),
            Delimiter::Brace => ("{", "}"),
            Delimiter::Bracket => ("[", "]"),
            Delimiter::None => {
                if let Some(capture) = spacing.capture.filter(|_| self.output) {
                    self.pieces.push(Piece {
                        form: Form::Capture(capture),
                        ..Piece::lexed(String::new(), group.open, spacing.joint)
                    });
                    return Ok(());
                }
                self.boundary(Form::Enter, group.open);
                self.trees(&group.stream, depth + 1)?;
                if let Some(last) = self.pieces.last_mut()
                    && !matches!(last.form, Form::Enter)
                {
                    last.joint = spacing.joint;
                    last.glue = false;
                }
                self.boundary(Form::Exit, group.close);
                return Ok(());
            }
        };
        self.pieces
            .push(Piece::lexed(open.to_owned(), group.open, spacing.open));
        self.trees(&group.stream, depth + 1)?;
        self.pieces
            .push(Piece::lexed(close.to_owned(), group.close, spacing.joint));
        Ok(())
    }
    fn boundary(&mut self, form: Form, span: u32) {
        self.pieces.push(Piece {
            form,
            ..Piece::lexed(String::new(), span, false)
        });
    }
    /// A doc comment kept whole: `#`, an optional `!` and `[doc = "…"]`,
    /// spelled as the comment rustc's stream holds.
    fn doc(&mut self, trees: &[Spaced], span: u32) -> Result<usize, &'static str> {
        let malformed = "procedural output has a malformed doc comment";
        let form = trees.first().and_then(|first| first.spacing.doc);
        let inner = matches!(
            trees.get(1),
            Some(Spaced {
                tree: Tree::Punct { ch: b'!', .. },
                ..
            })
        );
        let Some(Spaced {
            tree: Tree::Group(group),
            spacing,
        }) = trees.get(1 + usize::from(inner))
        else {
            return Err(malformed);
        };
        let body = match group.stream.as_slice() {
            [
                Spaced {
                    tree:
                        Tree::Ident {
                            symbol, raw: false, ..
                        },
                    ..
                },
                Spaced {
                    tree: Tree::Punct { ch: b'=', .. },
                    ..
                },
                Spaced {
                    tree: Tree::Literal(literal),
                    ..
                },
            ] if symbol == "doc"
                && literal.kind == crate::expand::procedural::codec::LiteralKind::Str
                && literal.suffix.is_none() =>
            {
                unescape(&literal.symbol).ok_or(malformed)?
            }
            _ => return Err(malformed),
        };
        let (spelling, kind) = match (form, inner) {
            (Some(Comment::Line), false) => (format!("///{body}"), Kind::OuterLineDoc),
            (Some(Comment::Line), true) => (format!("//!{body}"), Kind::InnerLineDoc),
            (Some(Comment::Block), false) => (format!("/**{body}*/"), Kind::OuterBlockDoc),
            (Some(Comment::Block), true) => (format!("/*!{body}*/"), Kind::InnerBlockDoc),
            (None, _) => return Err(malformed),
        };
        if form == Some(Comment::Line) && body.contains('\n') {
            return Err(malformed);
        }
        self.pieces.push(Piece {
            form: Form::Fixed(kind),
            ..Piece::lexed(spelling, span, spacing.joint)
        });
        Ok(2 + usize::from(inner))
    }
}

/// Classifies spelled pieces, gluing joint punctuation runs.
fn classify(
    pieces: &[Piece],
    text: &mut String,
    mut sink: impl FnMut(Event<'_>) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let mut index = 0;
    while index < pieces.len() {
        let piece = &pieces[index];
        match piece.form {
            Form::Fixed(kind) => {
                sink(Event::Token {
                    kind,
                    spelling: &piece.spelling,
                    span: piece.span,
                    joint: piece.joint,
                })?;
                index += 1;
                continue;
            }
            Form::Capture(capture) => {
                sink(Event::Capture {
                    capture,
                    joint: piece.joint,
                })?;
                index += 1;
                continue;
            }
            Form::Enter | Form::Exit => {
                sink(if matches!(piece.form, Form::Enter) {
                    Event::Enter
                } else {
                    Event::Exit
                })?;
                index += 1;
                continue;
            }
            Form::Lexed => {}
        }
        let mut end = index + 1;
        while pieces[end - 1].glue
            && pieces[end - 1].punctuation()
            && pieces.get(end).is_some_and(Piece::punctuation)
        {
            end += 1;
        }
        text.clear();
        let mut starts = Vec::with_capacity(end - index);
        for piece in &pieces[index..end] {
            starts.push(text.len());
            text.push_str(&piece.spelling);
        }
        // Spelled alone, `#!` must not read as a shebang.
        let mut lexer = Lexer::source(text, false).map_err(|e| e.message)?;
        let mut count = 0;
        while let Some(token) = lexer.next_token().map_err(|e| e.message)? {
            if matches!(
                token.kind,
                Kind::Whitespace
                    | Kind::LineComment
                    | Kind::BlockComment
                    | Kind::OuterLineDoc
                    | Kind::InnerLineDoc
                    | Kind::OuterBlockDoc
                    | Kind::InnerBlockDoc
            ) {
                return Err("procedural output tree does not spell a token");
            }
            count += 1;
            let first = starts.partition_point(|&start| start <= token.start as usize) - 1;
            let last = starts.partition_point(|&start| start < token.end as usize) - 1;
            sink(Event::Token {
                kind: token.kind,
                spelling: &text[token.start as usize..token.end as usize],
                span: pieces[index + first].span,
                joint: pieces[index + last].joint,
            })?;
        }
        if end == index + 1 && count != 1 {
            return Err("procedural output tree does not spell one token");
        }
        index = end;
    }
    Ok(())
}

/// The expansion image for the host's output trees.
pub(super) fn output(
    trees: &[Spaced],
    spans: &Spans,
    introduction: ExpansionId,
    (captures, registry): (&[u32], &Registry),
    package: &Package,
) -> Result<Stream, &'static str> {
    let mut speller = Speller {
        spans,
        output: true,
        pieces: Vec::new(),
    };
    speller.trees(trees, 0)?;
    let mut stream = Stream::default();
    let mut scratch = String::new();
    classify(&speller.pieces, &mut scratch, |event| {
        match event {
            Event::Token {
                kind,
                spelling,
                span,
                joint,
            } => {
                let row = spans.get(span)?;
                stream
                    .procedural_token(
                        kind,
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
                        joint,
                    )
                    .map_err(|e| e.message)?;
            }
            Event::Capture { capture, joint } => {
                if captures.binary_search(&capture).is_err() {
                    return Err("the host returned a capture it was not given");
                }
                // The capture re-enters as the text it was written as; its
                // group's span is where `macro_rules` substituted it.
                let (file, original) = crate::lex::token::ExpansionId::new(capture)
                    .and_then(|id| registry.original(id))
                    .map_err(|e| e.message)?;
                let location = Location {
                    file,
                    span: original,
                };
                let spelling = package
                    .unit(location.file)
                    .source
                    .text()
                    .get(location.span.start as usize..location.span.end as usize)
                    .ok_or("a returned capture's span is outside its source")?;
                stream
                    .procedural_capture(capture, spelling, location, joint)
                    .map_err(|e| e.message)?;
            }
            Event::Enter | Event::Exit => {}
        }
        Ok(())
    })?;
    Ok(stream)
}

/// The text `to_string` gives a stream: `RustGM`'s stringify printer over
/// the trees' tokens and spacing, as rustc's server prints with `pprust`.
pub(super) fn print(trees: &[Spaced], spans: &Spans) -> Result<String, &'static str> {
    let mut speller = Speller {
        spans,
        output: false,
        pieces: Vec::new(),
    };
    speller.trees(trees, 0)?;
    let mut printed = Printed {
        text: String::new(),
        frames: vec![Vec::new()],
        joints: Vec::new(),
    };
    let mut open = vec![0];
    let mut scratch = String::new();
    classify(&speller.pieces, &mut scratch, |event| {
        let frame = *open.last().ok_or("unbalanced invisible group")?;
        match event {
            Event::Token {
                kind,
                spelling,
                joint,
                ..
            } => printed.push(frame, kind, spelling, joint)?,
            Event::Enter => {
                open.push(printed.frames.len());
                printed.frames.push(Vec::new());
            }
            Event::Exit => {
                open.pop();
                let parent = *open.last().ok_or("unbalanced invisible group")?;
                let kind = Kind::interpolated(u32::try_from(frame).map_err(|_| "too many groups")?)
                    .map_err(|e| e.message)?;
                printed.push(parent, kind, " ", false)?;
            }
            Event::Capture { .. } => return Err("printing keeps no captures"),
        }
        Ok(())
    })?;
    stringify::render(FileId(0), &printed.frames[0], &printed).map_err(|e| e.message)
}

/// Classified tokens over one text, for the stringify printer. Each
/// delimiter-free group is a frame of its own, as a capture is.
struct Printed {
    text: String,
    frames: Vec<Vec<Token>>,
    /// Each token's spacing, by its start.
    joints: Vec<(u32, bool)>,
}
impl Printed {
    fn push(
        &mut self,
        frame: usize,
        kind: Kind,
        spelling: &str,
        joint: bool,
    ) -> Result<(), &'static str> {
        let start = u32::try_from(self.text.len()).map_err(|_| "printed text exceeds 32 bits")?;
        self.text.push_str(spelling);
        let end = u32::try_from(self.text.len()).map_err(|_| "printed text exceeds 32 bits")?;
        self.text.push(' ');
        self.joints.push((start, joint));
        self.frames
            .get_mut(frame)
            .ok_or("unknown printed group")?
            .push(Token { kind, start, end });
        Ok(())
    }
}
impl stringify::Sources for Printed {
    fn source(&self, _: FileId) -> &str {
        &self.text
    }
    fn joint(&self, _: FileId, token: Token) -> Result<bool, LexError> {
        self.joints
            .binary_search_by_key(&token.start, |&(start, _)| start)
            .map(|index| self.joints[index].1)
            .map_err(|_| error(token.start, "printed token has no spacing"))
    }
    fn capture(&self, id: crate::lex::token::ExpansionId) -> Result<(FileId, &[Token]), LexError> {
        self.frames
            .get(id.get() as usize)
            .map(|frame| (FileId(0), frame.as_slice()))
            .ok_or_else(|| error(0, "unknown printed group"))
    }
}

/// rustc's punctuation, as its lexer decides `Joint`: neither a delimiter
/// nor `_`, which is an identifier.
pub(super) fn punctuation(kind: Kind) -> bool {
    matches!(kind, Kind::Punctuation(p) if !matches!(
        p,
        Punctuation::OpenParen
            | Punctuation::CloseParen
            | Punctuation::OpenBrace
            | Punctuation::CloseBrace
            | Punctuation::OpenBracket
            | Punctuation::CloseBracket
            | Punctuation::Underscore
    ))
}
