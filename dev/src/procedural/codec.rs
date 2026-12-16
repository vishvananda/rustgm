use std::io;

use super::protocol::{MAX_DEPTH, MAX_FRAME, spacing};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Delimiter {
    Parenthesis,
    Brace,
    Bracket,
    None,
}

impl Delimiter {
    pub(crate) fn pair(self) -> (&'static str, &'static str) {
        match self {
            Self::Parenthesis => ("(", ")"),
            Self::Brace => ("{", "}"),
            Self::Bracket => ("[", "]"),
            Self::None => ("", ""),
        }
    }
}

pub(crate) struct Tree {
    pub(crate) kind: Node,
    pub(crate) span: u32,
    pub(crate) spacing: u8,
}

impl Tree {
    // The bridge splits compound punctuation into adjacent single characters.
    // Reuse the lexer table to find the first token when publishing it again.
    pub(crate) fn punctuation(&self, first: u8, rest: &[Self]) -> ([u8; 3], usize) {
        let mut bytes = [first; 3];
        let mut len = 1;
        let mut previous = self;
        for next in rest.iter().take(2) {
            if !matches!(previous.kind, Node::Punct(_, true)) {
                break;
            }
            let Node::Punct(ch, _) = next.kind else { break };
            bytes[len] = ch;
            len += 1;
            previous = next;
        }
        (
            bytes,
            crate::lexer::punctuation_len(&bytes[..len]).unwrap_or(1),
        )
    }
}

pub(crate) enum Node {
    Group(Delimiter, Box<Group>),
    Punct(u8, bool),
    Ident(Box<str>, bool),
    Literal(Box<Literal>),
}

pub(crate) struct Group {
    pub(crate) open: u32,
    pub(crate) close: u32,
    pub(crate) stream: Vec<Tree>,
    pub(crate) capture: Option<u32>,
}

pub(crate) struct Literal {
    pub(crate) kind: u8,
    pub(crate) hashes: u8,
    pub(crate) symbol: Box<str>,
    pub(crate) suffix: Option<Box<str>>,
}

impl Literal {
    pub(crate) fn spelling(&self, out: &mut String) {
        let (prefix, quote) = match self.kind {
            0 => ("b", "'"),
            1 => ("", "'"),
            4 => ("", "\""),
            5 => ("r", "\""),
            6 => ("b", "\""),
            7 => ("br", "\""),
            8 => ("c", "\""),
            9 => ("cr", "\""),
            _ => ("", ""),
        };
        out.push_str(prefix);
        out.extend(std::iter::repeat_n('#', self.hashes as usize));
        out.push_str(quote);
        out.push_str(&self.symbol);
        out.push_str(quote);
        out.extend(std::iter::repeat_n('#', self.hashes as usize));
        if let Some(suffix) = &self.suffix {
            out.push_str(suffix);
        }
    }
}

pub(crate) fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(crate) struct Writer {
    bytes: Vec<u8>,
    overflow: bool,
}

impl Writer {
    pub(crate) fn new(tag: u8) -> Self {
        Self {
            bytes: vec![0, 0, 0, 0, tag],
            overflow: false,
        }
    }

    // Keep an over-limit request from growing until the end of encoding.
    // frame() rejects the entire message before anything reaches the socket.
    fn append(&mut self, data: &[u8]) {
        if data.len() > MAX_FRAME + 4 - self.bytes.len() {
            self.overflow = true;
        } else if !self.overflow {
            self.bytes.extend_from_slice(data);
        }
    }

    fn count(&mut self, len: usize) {
        if let Ok(count) = u32::try_from(len) {
            self.word(count);
        } else {
            self.overflow = true;
        }
    }

    pub(crate) fn byte(&mut self, value: u8) {
        self.append(&[value]);
    }

    pub(crate) fn word(&mut self, value: u32) {
        self.append(&value.to_le_bytes());
    }

    pub(crate) fn wide(&mut self, value: u64) {
        self.append(&value.to_le_bytes());
    }

    pub(crate) fn text(&mut self, value: &str) {
        self.count(value.len());
        self.append(value.as_bytes());
    }

    pub(crate) fn optional_text(&mut self, value: Option<&str>) {
        self.byte(value.is_some().into());
        if let Some(value) = value {
            self.text(value);
        }
    }

    pub(crate) fn optional_span(&mut self, value: Option<u32>) {
        self.byte(value.is_some().into());
        if let Some(value) = value {
            self.word(value);
        }
    }

    pub(crate) fn stream(&mut self, trees: &[Tree]) {
        self.count(trees.len());
        for tree in trees {
            if self.overflow {
                break;
            }
            self.tree(tree);
            self.byte(tree.spacing);
            if let Node::Group(_, group) = &tree.kind
                && let Some(capture) = group.capture
            {
                self.word(capture);
            }
        }
    }

    pub(crate) fn tree(&mut self, tree: &Tree) {
        let span = tree.span;
        match &tree.kind {
            Node::Group(delimiter, group) => {
                self.byte(0);
                self.byte(*delimiter as u8);
                self.word(group.open);
                self.word(group.close);
                self.word(span);
                self.byte((!group.stream.is_empty()).into());
                if !group.stream.is_empty() {
                    self.stream(&group.stream);
                }
            }
            Node::Punct(ch, joint) => {
                self.byte(1);
                self.byte(*ch);
                self.byte((*joint).into());
                self.word(span);
            }
            Node::Ident(name, raw) => {
                self.byte(2);
                self.text(name);
                self.byte((*raw).into());
                self.word(span);
            }
            Node::Literal(lit) => {
                self.byte(3);
                self.byte(lit.kind);
                self.byte(lit.hashes);
                self.text(&lit.symbol);
                self.optional_text(lit.suffix.as_deref());
                self.word(span);
            }
        }
    }

    pub(crate) fn frame(mut self) -> io::Result<Vec<u8>> {
        if self.overflow {
            return Err(invalid("frame exceeds the protocol limit"));
        }
        let len =
            u32::try_from(self.bytes.len() - 4).map_err(|_| invalid("frame length exceeds u32"))?;
        self.bytes[..4].copy_from_slice(&len.to_le_bytes());
        Ok(self.bytes)
    }
}

pub(crate) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self(data)
    }

    pub(crate) fn take(&mut self, count: usize) -> io::Result<&'a [u8]> {
        let (head, tail) = self
            .0
            .split_at_checked(count)
            .ok_or_else(|| invalid("truncated frame"))?;
        self.0 = tail;
        Ok(head)
    }

    pub(crate) fn byte(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn flag(&mut self) -> io::Result<bool> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("invalid flag")),
        }
    }

    fn fixed<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        self.take(N)?
            .try_into()
            .map_err(|_| invalid("truncated frame"))
    }

    pub(crate) fn word(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.fixed()?))
    }

    pub(crate) fn wide(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.fixed()?))
    }

    pub(crate) fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let len = self.word()? as usize;
        self.take(len)
    }

    pub(crate) fn text(&mut self) -> io::Result<&'a str> {
        std::str::from_utf8(self.bytes()?).map_err(|_| invalid("invalid UTF-8"))
    }

    pub(crate) fn optional_text(&mut self) -> io::Result<Option<&'a str>> {
        if self.flag()? {
            self.text().map(Some)
        } else {
            Ok(None)
        }
    }

    pub(crate) fn end(&self) -> io::Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(invalid("trailing frame data"))
        }
    }

    pub(crate) fn stream(&mut self) -> io::Result<Vec<Tree>> {
        self.nested(0)
    }

    fn nested(&mut self, depth: usize) -> io::Result<Vec<Tree>> {
        if depth > MAX_DEPTH {
            return Err(invalid("groups nest deeper than the protocol limit"));
        }
        let count = self.word()? as usize;
        if count > self.0.len() / 8 {
            return Err(invalid("invalid token count"));
        }
        let mut trees = Vec::with_capacity(count);
        for _ in 0..count {
            let mut tree = self.tree(depth)?;
            let flags = self.byte()?;
            if flags & !spacing::ALL != 0 {
                return Err(invalid("unknown spacing flag"));
            }
            tree.spacing |= flags;
            if flags & spacing::CAPTURE != 0 {
                let Node::Group(Delimiter::None, group) = &mut tree.kind else {
                    return Err(invalid("capture must be a delimiter-free group"));
                };
                group.capture = Some(self.word()?);
            }
            trees.push(tree);
        }
        Ok(trees)
    }

    fn tree(&mut self, depth: usize) -> io::Result<Tree> {
        let (kind, span) = match self.byte()? {
            0 => {
                let delimiter = match self.byte()? {
                    0 => Delimiter::Parenthesis,
                    1 => Delimiter::Brace,
                    2 => Delimiter::Bracket,
                    3 => Delimiter::None,
                    _ => return Err(invalid("unknown delimiter")),
                };
                let open = self.word()?;
                let close = self.word()?;
                let span = self.word()?;
                let stream = if self.flag()? {
                    self.nested(depth + 1)?
                } else {
                    Vec::new()
                };
                (
                    Node::Group(
                        delimiter,
                        Box::new(Group {
                            open,
                            close,
                            stream,
                            capture: None,
                        }),
                    ),
                    span,
                )
            }
            1 => {
                let ch = self.byte()?;
                if !b"!#$%&'*+,-./:;<=>?@^|~".contains(&ch) {
                    return Err(invalid("invalid punctuation"));
                }
                (Node::Punct(ch, self.flag()?), self.word()?)
            }
            2 => (Node::Ident(self.text()?.into(), self.flag()?), self.word()?),
            3 => {
                let kind = self.byte()?;
                let hashes = self.byte()?;
                if kind > 10 || hashes != 0 && !matches!(kind, 5 | 7 | 9) {
                    return Err(invalid("invalid literal kind"));
                }
                let symbol = self.text()?.into();
                let suffix = self.optional_text()?.map(Into::into);
                (
                    Node::Literal(Box::new(Literal {
                        kind,
                        hashes,
                        symbol,
                        suffix,
                    })),
                    self.word()?,
                )
            }
            _ => return Err(invalid("invalid token tree")),
        };
        Ok(Tree {
            kind,
            span,
            spacing: 0,
        })
    }
}
