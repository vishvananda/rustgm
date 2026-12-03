//! The compilation's half of the procedural-macro host protocol.
//!
//! The host's half is `dev/proc-macro-server/src/wire.rs`; the formats are
//! the same, byte for byte. Every integer is little-endian.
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
//! - A span is a `u32` handle into the compilation's span table.
//!
//! This module only encodes and decodes; the driver moves the bytes.

/// The protocol version the host sends in its greeting.
pub const VERSION: u32 = 1;
/// The largest payload either side accepts.
pub const MAX_FRAME: usize = 64 << 20;
/// The deepest group nesting either side decodes.
pub const MAX_DEPTH: usize = 1024;

/// Payload tags.
pub mod tag {
    /// Compilation: run one entry.
    pub const EXPAND: u8 = 0x01;
    /// Compilation: the answer to the host's last callback.
    pub const REPLY: u8 = 0x02;
    /// Compilation: exit cleanly.
    pub const SHUTDOWN: u8 = 0x03;
    /// Host: version, identity key and entry count.
    pub const HELLO: u8 = 0x10;
    /// Host: a callback, answered by one `REPLY`.
    pub const CALL: u8 = 0x11;
    /// Host: a diagnostic or a tracked input, which has no answer.
    pub const NOTIFY: u8 = 0x12;
    /// Host: the entry's output stream.
    pub const RESULT: u8 = 0x13;
    /// Host: the entry panicked; the host aborts after this frame.
    pub const PANIC: u8 = 0x14;
}

/// The kind of an expansion request.
pub mod kind {
    pub const BANG: u8 = 0;
    pub const ATTRIBUTE: u8 = 1;
    pub const DERIVE: u8 = 2;
}

/// Notification kinds.
pub mod notify {
    pub const DIAGNOSTIC: u8 = 0;
    pub const ENVIRONMENT: u8 = 1;
    pub const PATH: u8 = 2;
}

/// Callback methods.
pub mod call {
    pub const FROM_STR: u8 = 0;
    pub const TO_STRING: u8 = 1;
    pub const LITERAL_FROM_STR: u8 = 2;
    pub const IDENT: u8 = 3;
    pub const DEBUG: u8 = 4;
    pub const PARENT: u8 = 5;
    pub const SOURCE: u8 = 6;
    pub const BYTE_RANGE: u8 = 7;
    pub const START: u8 = 8;
    pub const END: u8 = 9;
    pub const LINE: u8 = 10;
    pub const COLUMN: u8 = 11;
    pub const FILE: u8 = 12;
    pub const LOCAL_FILE: u8 = 13;
    pub const JOIN: u8 = 14;
    pub const SUBSPAN: u8 = 15;
    pub const RESOLVED_AT: u8 = 16;
    pub const SOURCE_TEXT: u8 = 17;
}

/// A group's delimiter, `None` included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delimiter {
    Parenthesis,
    Brace,
    Bracket,
    None,
}

/// A literal's kind; raw forms carry their hash count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiteralKind {
    Byte,
    Char,
    Integer,
    Float,
    Str,
    StrRaw(u8),
    ByteStr,
    ByteStrRaw(u8),
    CStr,
    CStrRaw(u8),
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Literal {
    pub kind: LiteralKind,
    /// The spelling without quotes, prefix, hashes or suffix.
    pub symbol: String,
    pub suffix: Option<String>,
    pub span: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub delimiter: Delimiter,
    pub open: u32,
    pub close: u32,
    pub entire: u32,
    pub stream: Vec<Tree>,
}

/// One token tree of the bridge's model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tree {
    Group(Group),
    Punct {
        ch: u8,
        joint: bool,
        span: u32,
    },
    Ident {
        symbol: String,
        raw: bool,
        span: u32,
    },
    Literal(Literal),
}

/// A diagnostic a macro emitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// 0 error, 1 warning, 2 note, 3 help.
    pub level: u8,
    pub message: String,
    pub spans: Vec<u32>,
    pub children: Vec<Self>,
}

/// One bound of a `subspan` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    Included(u64),
    Excluded(u64),
    Unbounded,
}

pub type Result<T> = std::result::Result<T, &'static str>;

fn length(value: usize) -> Result<u32> {
    u32::try_from(value).map_err(|_| "length exceeds the protocol's 32 bits")
}

/// The payload length a frame header announces.
///
/// # Errors
/// Rejects an empty payload and one beyond [`MAX_FRAME`].
pub fn payload_length(header: [u8; 4]) -> Result<usize> {
    let size = usize::try_from(u32::from_le_bytes(header))
        .map_err(|_| "frame length exceeds the address space")?;
    if size == 0 || size > MAX_FRAME {
        return Err("frame length is outside the protocol limit");
    }
    Ok(size)
}

/// One outgoing frame.
pub struct Writer {
    bytes: Vec<u8>,
}
impl Writer {
    #[must_use]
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
    /// # Errors
    /// Rejects text longer than the protocol's lengths.
    pub fn text(&mut self, value: &str) -> Result<()> {
        self.word(length(value.len())?);
        self.bytes.extend_from_slice(value.as_bytes());
        Ok(())
    }
    /// # Errors
    /// Rejects text longer than the protocol's lengths.
    pub fn optional_text(&mut self, value: Option<&str>) -> Result<()> {
        self.flag(value.is_some());
        value.map_or(Ok(()), |value| self.text(value))
    }
    pub fn optional_span(&mut self, value: Option<u32>) {
        self.flag(value.is_some());
        if let Some(span) = value {
            self.word(span);
        }
    }
    /// # Errors
    /// Rejects a stream longer than the protocol's lengths.
    pub fn stream(&mut self, stream: &[Tree]) -> Result<()> {
        self.word(length(stream.len())?);
        for tree in stream {
            self.tree(tree)?;
        }
        Ok(())
    }
    fn tree(&mut self, tree: &Tree) -> Result<()> {
        match tree {
            Tree::Group(group) => {
                self.byte(0);
                self.byte(match group.delimiter {
                    Delimiter::Parenthesis => 0,
                    Delimiter::Brace => 1,
                    Delimiter::Bracket => 2,
                    Delimiter::None => 3,
                });
                self.word(group.open);
                self.word(group.close);
                self.word(group.entire);
                self.flag(true);
                self.stream(&group.stream)?;
            }
            Tree::Punct { ch, joint, span } => {
                self.byte(1);
                self.byte(*ch);
                self.flag(*joint);
                self.word(*span);
            }
            Tree::Ident { symbol, raw, span } => {
                self.byte(2);
                self.text(symbol)?;
                self.flag(*raw);
                self.word(*span);
            }
            Tree::Literal(literal) => self.literal(literal)?,
        }
        Ok(())
    }
    /// A literal tree, tag byte included.
    ///
    /// # Errors
    /// Rejects text longer than the protocol's lengths.
    pub fn literal(&mut self, literal: &Literal) -> Result<()> {
        let (kind, hashes) = match literal.kind {
            LiteralKind::Byte => (0, 0),
            LiteralKind::Char => (1, 0),
            LiteralKind::Integer => (2, 0),
            LiteralKind::Float => (3, 0),
            LiteralKind::Str => (4, 0),
            LiteralKind::StrRaw(hashes) => (5, hashes),
            LiteralKind::ByteStr => (6, 0),
            LiteralKind::ByteStrRaw(hashes) => (7, hashes),
            LiteralKind::CStr => (8, 0),
            LiteralKind::CStrRaw(hashes) => (9, hashes),
            LiteralKind::Error => (10, 0),
        };
        self.byte(3);
        self.byte(kind);
        self.byte(hashes);
        self.text(&literal.symbol)?;
        self.optional_text(literal.suffix.as_deref())?;
        self.word(literal.span);
        Ok(())
    }
    /// The whole frame: its length, then its payload.
    ///
    /// # Errors
    /// Rejects a payload beyond [`MAX_FRAME`].
    pub fn finish(mut self) -> Result<Vec<u8>> {
        let payload = self.bytes.len() - 4;
        if payload > MAX_FRAME {
            return Err("frame exceeds the protocol limit");
        }
        self.bytes[..4].copy_from_slice(&length(payload)?.to_le_bytes());
        Ok(self.bytes)
    }
}

/// One incoming payload, read in order.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    /// The payload's tag and a reader over the rest.
    ///
    /// # Errors
    /// Rejects an empty payload.
    pub fn new(payload: &'a [u8]) -> Result<(u8, Self)> {
        let (&tag, _) = payload.split_first().ok_or("frame has no tag")?;
        Ok((
            tag,
            Self {
                bytes: payload,
                at: 1,
            },
        ))
    }
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let end = self
            .at
            .checked_add(count)
            .filter(|&end| end <= self.bytes.len())
            .ok_or("frame ends early")?;
        let bytes = &self.bytes[self.at..end];
        self.at = end;
        Ok(bytes)
    }
    /// # Errors
    /// Rejects a frame that ends early.
    pub fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    /// # Errors
    /// Rejects a byte other than 0 or 1.
    pub fn flag(&mut self) -> Result<bool> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("flag is neither 0 nor 1"),
        }
    }
    /// # Errors
    /// Rejects a frame that ends early.
    pub fn word(&mut self) -> Result<u32> {
        let mut bytes = [0; 4];
        bytes.copy_from_slice(self.take(4)?);
        Ok(u32::from_le_bytes(bytes))
    }
    /// # Errors
    /// Rejects a frame that ends early.
    pub fn wide(&mut self) -> Result<u64> {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(bytes))
    }
    /// A list count; every item takes at least one byte.
    ///
    /// # Errors
    /// Rejects a count beyond the rest of the frame.
    pub fn count(&mut self) -> Result<usize> {
        let count = usize::try_from(self.word()?).map_err(|_| "count overflows")?;
        if count > self.bytes.len() - self.at {
            return Err("count exceeds the frame");
        }
        Ok(count)
    }
    /// # Errors
    /// Rejects text that is not UTF-8 or ends early.
    pub fn text(&mut self) -> Result<String> {
        let size = self.count()?;
        String::from_utf8(self.take(size)?.to_vec()).map_err(|_| "text is not UTF-8")
    }
    /// # Errors
    /// Rejects a malformed option.
    pub fn optional_text(&mut self) -> Result<Option<String>> {
        if self.flag()? {
            self.text().map(Some)
        } else {
            Ok(None)
        }
    }
    /// # Errors
    /// Rejects a malformed stream.
    pub fn stream(&mut self) -> Result<Vec<Tree>> {
        self.nested(0)
    }
    fn nested(&mut self, depth: usize) -> Result<Vec<Tree>> {
        if depth > MAX_DEPTH {
            return Err("groups nest deeper than the protocol limit");
        }
        let count = self.count()?;
        let mut trees = Vec::with_capacity(count);
        for _ in 0..count {
            trees.push(self.tree(depth)?);
        }
        Ok(trees)
    }
    fn tree(&mut self, depth: usize) -> Result<Tree> {
        Ok(match self.byte()? {
            0 => {
                let delimiter = match self.byte()? {
                    0 => Delimiter::Parenthesis,
                    1 => Delimiter::Brace,
                    2 => Delimiter::Bracket,
                    3 => Delimiter::None,
                    _ => return Err("unknown delimiter"),
                };
                let (open, close, entire) = (self.word()?, self.word()?, self.word()?);
                let stream = if self.flag()? {
                    self.nested(depth + 1)?
                } else {
                    Vec::new()
                };
                Tree::Group(Group {
                    delimiter,
                    open,
                    close,
                    entire,
                    stream,
                })
            }
            1 => Tree::Punct {
                ch: self.byte()?,
                joint: self.flag()?,
                span: self.word()?,
            },
            2 => Tree::Ident {
                symbol: self.text()?,
                raw: self.flag()?,
                span: self.word()?,
            },
            3 => Tree::Literal(self.literal_body()?),
            _ => return Err("unknown tree tag"),
        })
    }
    fn literal_body(&mut self) -> Result<Literal> {
        let (kind, hashes) = (self.byte()?, self.byte()?);
        let kind = match (kind, hashes) {
            (0, 0) => LiteralKind::Byte,
            (1, 0) => LiteralKind::Char,
            (2, 0) => LiteralKind::Integer,
            (3, 0) => LiteralKind::Float,
            (4, 0) => LiteralKind::Str,
            (5, _) => LiteralKind::StrRaw(hashes),
            (6, 0) => LiteralKind::ByteStr,
            (7, _) => LiteralKind::ByteStrRaw(hashes),
            (8, 0) => LiteralKind::CStr,
            (9, _) => LiteralKind::CStrRaw(hashes),
            (10, 0) => LiteralKind::Error,
            _ => return Err("unknown literal kind"),
        };
        Ok(Literal {
            kind,
            symbol: self.text()?,
            suffix: self.optional_text()?,
            span: self.word()?,
        })
    }
    /// # Errors
    /// Rejects a malformed diagnostic or one nested beyond [`MAX_DEPTH`].
    pub fn diagnostic(&mut self) -> Result<Diagnostic> {
        self.nested_diagnostic(0)
    }
    fn nested_diagnostic(&mut self, depth: usize) -> Result<Diagnostic> {
        if depth > MAX_DEPTH {
            return Err("diagnostic notes nest deeper than the protocol limit");
        }
        let level = self.byte()?;
        if level > 3 {
            return Err("unknown diagnostic level");
        }
        let message = self.text()?;
        let count = self.count()?;
        let mut spans = Vec::with_capacity(count);
        for _ in 0..count {
            spans.push(self.word()?);
        }
        let count = self.count()?;
        let mut children = Vec::with_capacity(count);
        for _ in 0..count {
            children.push(self.nested_diagnostic(depth + 1)?);
        }
        Ok(Diagnostic {
            level,
            message,
            spans,
            children,
        })
    }
    /// # Errors
    /// Rejects an unknown bound.
    pub fn bound(&mut self) -> Result<Bound> {
        Ok(match self.byte()? {
            0 => Bound::Included(self.wide()?),
            1 => Bound::Excluded(self.wide()?),
            2 => Bound::Unbounded,
            _ => return Err("unknown bound"),
        })
    }
    /// # Errors
    /// Rejects unread bytes.
    pub fn end(&self) -> Result<()> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err("frame has trailing bytes")
        }
    }
}
