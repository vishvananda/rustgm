//! Frames and values exchanged with the compilation.
//!
//! The compilation's half is `dev/src/expand/procedural/codec.rs`; every
//! expansion runs both. Every integer is little-endian.
//!
//! - A frame is a `u32` payload length, then the payload. A payload starts
//!   with a tag byte and holds at most [`MAX_FRAME`] bytes.
//! - A string is a `u32` byte length, then UTF-8 bytes.
//! - An option is a byte, 0 or 1, then the value when it is 1.
//! - A list is a `u32` count, then the items.
//! - A stream is a list of trees. A tree is a tag byte, then:
//!   - group (0): delimiter byte, open, close and entire spans, optional stream
//!   - punct (1): character byte, joint byte, span
//!   - ident (2): symbol, raw byte, span
//!   - literal (3): kind byte, raw hash count byte, symbol, optional suffix,
//!     span
//!
//!   and then its spacing: a flags byte, followed by a `u32` capture when
//!   [`spacing::CAPTURE`] is set.
//! - A span is a `u32` handle into the compilation's span table.
use std::io::{self, Read, Write};

use proc_macro::Delimiter;
use proc_macro::bridge::{DelimSpan, Group, Ident, LitKind, Literal, Punct, TokenTree};

pub use crate::protocol::{MAX_DEPTH, MAX_FRAME, VERSION, kind, notify, spacing, tag};

/// Span handles, as the bridge's server sees them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Span(pub u32);

/// Symbols keep their text; the compilation interns them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Symbol(pub String);

/// One token stream. Each tree keeps the spacing rustc's streams record,
/// until the macro takes the stream apart into trees.
#[derive(Clone, Default)]
pub struct Stream(pub Vec<Spaced>);

/// What rustc's streams record about a tree and the bridge's trees do not
/// show: the compilation's `codec::Spacing`, which the host only carries.
#[derive(Clone, Copy, Default)]
pub struct Spacing {
    /// The [`spacing`] flags.
    pub flags: u8,
    /// The capture a delimiter-free group stands for.
    pub capture: Option<u32>,
}

/// A tree and its spacing.
#[derive(Clone)]
pub struct Spaced {
    pub tree: Tree,
    pub spacing: Spacing,
}
impl Spaced {
    /// A tree the macro built, which rustc's server gives `Alone` spacing
    /// unless it is joint punctuation.
    pub fn new(tree: Tree) -> Self {
        let joint = matches!(&tree, TokenTree::Punct(punct) if punct.joint);
        Self {
            tree,
            spacing: Spacing {
                flags: if joint { spacing::JOINT } else { 0 },
                capture: None,
            },
        }
    }
}

pub type Tree = TokenTree<Stream, Span, Symbol>;

pub fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

fn length(value: usize) -> io::Result<u32> {
    u32::try_from(value).map_err(|_| invalid("length exceeds the protocol's 32 bits"))
}

/// One outgoing payload.
pub struct Writer {
    bytes: Vec<u8>,
}
impl Writer {
    pub fn new(tag: u8) -> Self {
        Self {
            bytes: vec![0, 0, 0, 0, tag],
        }
    }
    pub fn byte(&mut self, value: u8) {
        self.bytes.push(value);
    }
    pub fn flag(&mut self, value: bool) {
        self.byte(u8::from(value));
    }
    pub fn word(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }
    pub fn wide(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }
    pub fn size(&mut self, value: usize) -> io::Result<()> {
        self.wide(u64::try_from(value).map_err(|_| invalid("size exceeds 64 bits"))?);
        Ok(())
    }
    pub fn text(&mut self, value: &str) -> io::Result<()> {
        self.word(length(value.len())?);
        self.bytes.extend_from_slice(value.as_bytes());
        Ok(())
    }
    pub fn optional_text(&mut self, value: Option<&str>) -> io::Result<()> {
        self.flag(value.is_some());
        value.map_or(Ok(()), |value| self.text(value))
    }
    pub fn span(&mut self, span: Span) {
        self.word(span.0);
    }
    pub fn stream(&mut self, stream: &Stream) -> io::Result<()> {
        self.word(length(stream.0.len())?);
        for spaced in &stream.0 {
            self.tree(&spaced.tree)?;
            let Spacing { flags, capture } = spaced.spacing;
            match capture {
                Some(capture) => {
                    self.byte(flags | spacing::CAPTURE);
                    self.word(capture);
                }
                None => self.byte(flags & !spacing::CAPTURE),
            }
        }
        Ok(())
    }
    fn tree(&mut self, tree: &Tree) -> io::Result<()> {
        match tree {
            TokenTree::Group(group) => {
                self.byte(0);
                self.byte(delimiter_byte(group.delimiter));
                self.span(group.span.open);
                self.span(group.span.close);
                self.span(group.span.entire);
                self.flag(group.stream.is_some());
                if let Some(stream) = &group.stream {
                    self.stream(stream)?;
                }
            }
            TokenTree::Punct(punct) => {
                self.byte(1);
                self.byte(punct.ch);
                self.flag(punct.joint);
                self.span(punct.span);
            }
            TokenTree::Ident(ident) => {
                self.byte(2);
                self.text(&ident.sym.0)?;
                self.flag(ident.is_raw);
                self.span(ident.span);
            }
            TokenTree::Literal(literal) => self.literal(literal)?,
        }
        Ok(())
    }
    pub fn literal(&mut self, literal: &Literal<Span, Symbol>) -> io::Result<()> {
        let (kind, hashes) = kind_bytes(literal.kind);
        self.byte(3);
        self.byte(kind);
        self.byte(hashes);
        self.text(&literal.symbol.0)?;
        self.optional_text(literal.suffix.as_ref().map(|suffix| suffix.0.as_str()))?;
        self.span(literal.span);
        Ok(())
    }
    /// Write the frame: its length, then its payload.
    pub fn send(mut self, out: &mut impl Write) -> io::Result<()> {
        let payload = self.bytes.len() - 4;
        if payload > MAX_FRAME {
            return Err(invalid("frame exceeds the protocol limit"));
        }
        self.bytes[..4].copy_from_slice(&length(payload)?.to_le_bytes());
        out.write_all(&self.bytes)?;
        out.flush()
    }
}

/// One incoming payload, read in order.
pub struct Reader {
    bytes: Vec<u8>,
    at: usize,
}
impl Reader {
    /// Read one frame, whose first byte is its tag.
    pub fn receive(input: &mut impl Read) -> io::Result<(u8, Self)> {
        let mut header = [0; 4];
        input.read_exact(&mut header)?;
        let size = usize::try_from(u32::from_le_bytes(header))
            .map_err(|_| invalid("frame length exceeds the address space"))?;
        if size == 0 || size > MAX_FRAME {
            return Err(invalid("frame length is outside the protocol limit"));
        }
        let mut bytes = vec![0; size];
        input.read_exact(&mut bytes)?;
        let mut reader = Self { bytes, at: 0 };
        let tag = reader.byte()?;
        Ok((tag, reader))
    }
    fn take(&mut self, count: usize) -> io::Result<&[u8]> {
        let end = self
            .at
            .checked_add(count)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| invalid("frame ends early"))?;
        let bytes = &self.bytes[self.at..end];
        self.at = end;
        Ok(bytes)
    }
    pub fn byte(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn flag(&mut self) -> io::Result<bool> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("flag is neither 0 nor 1")),
        }
    }
    pub fn word(&mut self) -> io::Result<u32> {
        let mut bytes = [0; 4];
        bytes.copy_from_slice(self.take(4)?);
        Ok(u32::from_le_bytes(bytes))
    }
    pub fn wide(&mut self) -> io::Result<u64> {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(bytes))
    }
    pub fn size(&mut self) -> io::Result<usize> {
        usize::try_from(self.wide()?).map_err(|_| invalid("size exceeds the address space"))
    }
    fn count(&mut self) -> io::Result<usize> {
        let count = usize::try_from(self.word()?).map_err(|_| invalid("count overflows"))?;
        // Every item takes at least one byte.
        if count > self.bytes.len() - self.at {
            return Err(invalid("count exceeds the frame"));
        }
        Ok(count)
    }
    pub fn text(&mut self) -> io::Result<String> {
        let size = self.count()?;
        String::from_utf8(self.take(size)?.to_vec()).map_err(|_| invalid("text is not UTF-8"))
    }
    pub fn optional_text(&mut self) -> io::Result<Option<String>> {
        if self.flag()? {
            self.text().map(Some)
        } else {
            Ok(None)
        }
    }
    pub fn span(&mut self) -> io::Result<Span> {
        self.word().map(Span)
    }
    pub fn optional_span(&mut self) -> io::Result<Option<Span>> {
        if self.flag()? {
            self.span().map(Some)
        } else {
            Ok(None)
        }
    }
    pub fn stream(&mut self) -> io::Result<Stream> {
        self.nested(0)
    }
    fn nested(&mut self, depth: usize) -> io::Result<Stream> {
        if depth > MAX_DEPTH {
            return Err(invalid("groups nest deeper than the protocol limit"));
        }
        let count = self.count()?;
        let mut trees = Vec::with_capacity(count);
        for _ in 0..count {
            let tree = self.tree(depth)?;
            let flags = self.byte()?;
            if flags & !spacing::ALL != 0 {
                return Err(invalid("unknown spacing flag"));
            }
            let capture = if flags & spacing::CAPTURE == 0 {
                None
            } else {
                Some(self.word()?)
            };
            trees.push(Spaced {
                tree,
                spacing: Spacing { flags, capture },
            });
        }
        Ok(Stream(trees))
    }
    fn tree(&mut self, depth: usize) -> io::Result<Tree> {
        Ok(match self.byte()? {
            0 => {
                let delimiter = delimiter(self.byte()?)?;
                let span = DelimSpan {
                    open: self.span()?,
                    close: self.span()?,
                    entire: self.span()?,
                };
                let stream = if self.flag()? {
                    Some(self.nested(depth + 1)?)
                } else {
                    None
                };
                TokenTree::Group(Group {
                    delimiter,
                    stream,
                    span,
                })
            }
            1 => TokenTree::Punct(Punct {
                ch: self.byte()?,
                joint: self.flag()?,
                span: self.span()?,
            }),
            2 => TokenTree::Ident(Ident {
                sym: Symbol(self.text()?),
                is_raw: self.flag()?,
                span: self.span()?,
            }),
            3 => TokenTree::Literal(self.literal_body()?),
            _ => return Err(invalid("unknown tree tag")),
        })
    }
    /// A literal tree, including its tag byte.
    pub fn literal(&mut self) -> io::Result<Literal<Span, Symbol>> {
        if self.byte()? != 3 {
            return Err(invalid("expected a literal"));
        }
        self.literal_body()
    }
    fn literal_body(&mut self) -> io::Result<Literal<Span, Symbol>> {
        let kind = literal_kind(self.byte()?, self.byte()?)?;
        Ok(Literal {
            kind,
            symbol: Symbol(self.text()?),
            suffix: self.optional_text()?.map(Symbol),
            span: self.span()?,
        })
    }
    /// Every byte of the frame was read.
    pub fn end(&self) -> io::Result<()> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(invalid("frame has trailing bytes"))
        }
    }
}

fn delimiter_byte(delimiter: Delimiter) -> u8 {
    match delimiter {
        Delimiter::Parenthesis => 0,
        Delimiter::Brace => 1,
        Delimiter::Bracket => 2,
        Delimiter::None => 3,
    }
}

fn delimiter(byte: u8) -> io::Result<Delimiter> {
    Ok(match byte {
        0 => Delimiter::Parenthesis,
        1 => Delimiter::Brace,
        2 => Delimiter::Bracket,
        3 => Delimiter::None,
        _ => return Err(invalid("unknown delimiter")),
    })
}

fn kind_bytes(kind: LitKind) -> (u8, u8) {
    match kind {
        LitKind::Byte => (0, 0),
        LitKind::Char => (1, 0),
        LitKind::Integer => (2, 0),
        LitKind::Float => (3, 0),
        LitKind::Str => (4, 0),
        LitKind::StrRaw(hashes) => (5, hashes),
        LitKind::ByteStr => (6, 0),
        LitKind::ByteStrRaw(hashes) => (7, hashes),
        LitKind::CStr => (8, 0),
        LitKind::CStrRaw(hashes) => (9, hashes),
        LitKind::ErrWithGuar => (10, 0),
    }
}

fn literal_kind(kind: u8, hashes: u8) -> io::Result<LitKind> {
    Ok(match (kind, hashes) {
        (0, 0) => LitKind::Byte,
        (1, 0) => LitKind::Char,
        (2, 0) => LitKind::Integer,
        (3, 0) => LitKind::Float,
        (4, 0) => LitKind::Str,
        (5, _) => LitKind::StrRaw(hashes),
        (6, 0) => LitKind::ByteStr,
        (7, _) => LitKind::ByteStrRaw(hashes),
        (8, 0) => LitKind::CStr,
        (9, _) => LitKind::CStrRaw(hashes),
        (10, 0) => LitKind::ErrWithGuar,
        _ => return Err(invalid("unknown literal kind")),
    })
}
