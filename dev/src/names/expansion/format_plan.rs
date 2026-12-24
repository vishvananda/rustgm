use std::ops::Range;

use crate::identifier::{is_continue, is_start};
use crate::interner::{NameId, Names};

use super::HashMap;

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy)]
pub(super) enum Formatter {
    Display,
    Debug,
    Octal,
    LowerHex,
    UpperHex,
    Pointer,
    Binary,
    LowerExp,
    UpperExp,
    Count,
}

impl Formatter {
    const ALL: [Self; 10] = [
        Self::Display,
        Self::Debug,
        Self::Octal,
        Self::LowerHex,
        Self::UpperHex,
        Self::Pointer,
        Self::Binary,
        Self::LowerExp,
        Self::UpperExp,
        Self::Count,
    ];

    pub(super) fn constructor(self) -> &'static str {
        match self {
            Self::Display => "new_display",
            Self::Debug => "new_debug",
            Self::Octal => "new_octal",
            Self::LowerHex => "new_lower_hex",
            Self::UpperHex => "new_upper_hex",
            Self::Pointer => "new_pointer",
            Self::Binary => "new_binary",
            Self::LowerExp => "new_lower_exp",
            Self::UpperExp => "new_upper_exp",
            Self::Count => "from_usize",
        }
    }

    fn bit(self) -> u16 {
        1 << self as u16
    }
}

#[derive(Clone, Copy)]
pub(super) struct Descriptor {
    pub(super) operand: u16,
    pub(super) formatter: Formatter,
}

#[derive(Default)]
struct Operand {
    formatters: u16,
    first_descriptor: u16,
}

impl Descriptor {
    fn index(self, operands: &[Operand]) -> Result<u16> {
        let operand = &operands[self.operand as usize];
        let preceding = operand.formatters & (self.formatter.bit() - 1);
        let preceding =
            u16::try_from(preceding.count_ones()).map_err(|_| "too many format descriptors")?;
        operand
            .first_descriptor
            .checked_add(preceding)
            .ok_or("too many format descriptors")
    }
}

#[derive(Clone, Copy, Default)]
enum Count {
    #[default]
    Absent,
    Literal(u16),
    Argument(u16),
}

const DEFAULT_FLAGS: u32 = (' ' as u32) | (3 << 29);

struct Placeholder {
    value: Descriptor,
    flags: u32,
    width: Count,
    precision: Count,
}

enum Piece {
    Literal(Range<usize>),
    Placeholder(Placeholder),
}

pub(super) enum Encoding {
    ExistingLiteral(u32),
    Literal(String),
    Folded(String),
    Template {
        bytes: Vec<u8>,
        descriptors: Vec<Descriptor>,
        captures: Vec<Box<str>>,
        static_operands: bool,
    },
}

enum LiteralFold {
    Dynamic,
    Text(String),
    StaticOperands,
}

struct Planner<'a> {
    names: &'a mut Names,
    named: HashMap<NameId, u16>,
    allow_capture: bool,
    implicit: usize,
    first_implicit: Option<usize>,
    explicit_count: usize,
    operands: Vec<Operand>,
    captures: Vec<Box<str>>,
}

pub(super) enum FormatSite {
    Template,
    Byte(usize),
    Operand(usize),
}

pub(super) struct FormatError {
    pub(super) message: &'static str,
    pub(super) site: FormatSite,
}

impl FormatError {
    fn at(offset: usize, message: &'static str) -> Self {
        Self {
            message,
            site: FormatSite::Byte(offset),
        }
    }
}

impl From<&'static str> for FormatError {
    fn from(message: &'static str) -> Self {
        Self {
            message,
            site: FormatSite::Template,
        }
    }
}

pub(super) fn encode(
    format: &str,
    newline: bool,
    allow_capture: bool,
    explicit_count: usize,
    named_items: HashMap<NameId, u16>,
    names: &mut Names,
    append_display_literal: impl FnMut(u16, &mut Option<String>) -> bool,
) -> std::result::Result<Encoding, FormatError> {
    let mut planner = Planner {
        names,
        named: named_items,
        allow_capture,
        explicit_count,
        implicit: 0,
        first_implicit: None,
        operands: (0..explicit_count).map(|_| Operand::default()).collect(),
        captures: Vec::new(),
    };
    let mut pieces = Vec::new();
    let mut literal = String::new();
    let mut literal_start = 0;
    let mut rest = format;
    while let Some(next) = rest.find(['{', '}']) {
        literal.push_str(&rest[..next]);
        let brace = rest.as_bytes()[next];
        rest = &rest[next + 1..];
        if rest.as_bytes().first() == Some(&brace) {
            literal.push(char::from(brace));
            rest = &rest[1..];
            continue;
        }
        let start = format.len() - rest.len();
        if brace == b'}' {
            return Err(FormatError::at(
                start - 1,
                "unmatched closing brace in format string",
            ));
        }
        let Some(end) = rest.find('}') else {
            return Err(FormatError::at(
                format.len(),
                "unclosed placeholder in format string",
            ));
        };
        if let Some(nested) = rest[..end].find('{') {
            return Err(FormatError::at(
                start + nested,
                "unexpected opening brace in format placeholder",
            ));
        }
        if literal_start < literal.len() {
            pieces.push(Piece::Literal(literal_start..literal.len()));
        }
        literal_start = literal.len();
        pieces.push(Piece::Placeholder(
            planner.placeholder(&rest[..end], start)?,
        ));
        rest = &rest[end + 1..];
    }
    literal.push_str(rest);
    if newline {
        literal.push('\n');
    }
    if let Some(index) = planner
        .operands
        .iter()
        .position(|operand| operand.formatters == 0)
    {
        return Err(FormatError {
            message: "supplied formatting argument is unused",
            site: FormatSite::Operand(index),
        });
    }
    planner
        .finish(literal, pieces, literal_start, append_display_literal)
        .map_err(Into::into)
}

impl Planner<'_> {
    fn argument(&mut self, position: &str) -> Result<u16> {
        let index = if position.is_empty() {
            let next = self.implicit;
            self.implicit += 1;
            next
        } else if position.bytes().all(|byte| byte.is_ascii_digit()) {
            position
                .parse::<usize>()
                .map_err(|_| "format argument index is too large")?
        } else {
            if !valid_name(position) {
                return Err("invalid named format argument");
            }
            let name = self.names.intern(position);
            if let Some(&index) = self.named.get(&name) {
                return Ok(index);
            }
            if !self.allow_capture {
                return Err("named format argument must be supplied for a generated format string");
            }
            let index =
                u16::try_from(self.operands.len()).map_err(|_| "too many format operands")?;
            self.operands.push(Operand::default());
            self.captures.push(position.into());
            self.named.insert(name, index);
            return Ok(index);
        };
        if index >= self.explicit_count {
            return Err("format argument index has no supplied operand");
        }
        u16::try_from(index).map_err(|_| "format argument index is too large")
    }

    fn descriptor(&mut self, operand: u16, formatter: Formatter) -> Descriptor {
        self.operands[operand as usize].formatters |= formatter.bit();
        Descriptor { operand, formatter }
    }

    fn placeholder(
        &mut self,
        inside: &str,
        start: usize,
    ) -> std::result::Result<Placeholder, FormatError> {
        let inside = inside.trim_end();
        let end = start + inside.len();
        let (position, options) = inside.split_once(':').unwrap_or((inside, ""));
        let position = position.trim_end();
        let (rest, mut flags) = alignment(options);
        let rest = if let Some(rest) = rest.strip_prefix('+') {
            flags |= 1 << 21;
            rest
        } else if let Some(rest) = rest.strip_prefix('-') {
            flags |= 1 << 22;
            rest
        } else {
            rest
        };
        let rest = if let Some(rest) = rest.strip_prefix('#') {
            flags |= 1 << 23;
            rest
        } else {
            rest
        };
        let rest = if let Some(rest) = rest.strip_prefix('0').filter(|rest| !rest.starts_with('$'))
        {
            flags |= 1 << 24;
            rest
        } else {
            rest
        };
        let (width, rest) = self
            .count(rest)
            .map_err(|message| FormatError::at(end - rest.len(), message))?;
        let precision_start = end - rest.len();
        let (precision, rest) = if let Some(rest) = rest.strip_prefix('.') {
            if let Some(rest) = rest.strip_prefix('*') {
                let offset = *self.first_implicit.get_or_insert(precision_start);
                let operand = self
                    .argument("")
                    .map_err(|message| FormatError::at(offset, message))?;
                self.descriptor(operand, Formatter::Count);
                (Count::Argument(operand), rest)
            } else {
                self.count(rest)
                    .map_err(|message| FormatError::at(precision_start, message))?
            }
        } else {
            (Count::Absent, rest)
        };
        let formatter = match rest {
            "" => Formatter::Display,
            "?" => Formatter::Debug,
            "x?" | "X?" => {
                flags |= if rest == "x?" { 1 << 25 } else { 1 << 26 };
                Formatter::Debug
            }
            "o" => Formatter::Octal,
            "x" => Formatter::LowerHex,
            "X" => Formatter::UpperHex,
            "p" => Formatter::Pointer,
            "b" => Formatter::Binary,
            "e" => Formatter::LowerExp,
            "E" => Formatter::UpperExp,
            _ => {
                let offset = end - rest.len() + usize::from(rest.starts_with('?'));
                return Err(FormatError::at(offset, "invalid formatting trait or flags"));
            }
        };
        if !matches!(width, Count::Absent) {
            flags |= 1 << 27;
        }
        if !matches!(precision, Count::Absent) {
            flags |= 1 << 28;
        }
        // Implicit arguments share a diagnostic starting at the first
        // placeholder. A numbered operand identifies its own index.
        let offset = if position.is_empty() {
            *self.first_implicit.get_or_insert(start - 1)
        } else {
            start + position.len() - position.trim_start().len()
        };
        let operand = self
            .argument(position)
            .map_err(|message| FormatError::at(offset, message))?;
        let value = self.descriptor(operand, formatter);
        Ok(Placeholder {
            value,
            flags,
            width,
            precision,
        })
    }

    fn count<'b>(&mut self, input: &'b str) -> Result<(Count, &'b str)> {
        let digits = input.bytes().take_while(u8::is_ascii_digit).count();
        let end = if digits == 0 {
            input.find(|ch| !is_continue(ch)).unwrap_or(input.len())
        } else {
            digits
        };
        if end != 0
            && let Some(rest) = input[end..].strip_prefix('$')
        {
            let argument = self.argument(&input[..end])?;
            self.descriptor(argument, Formatter::Count);
            return Ok((Count::Argument(argument), rest));
        }
        if digits != 0 {
            let value = input[..digits]
                .parse()
                .map_err(|_| "format width or precision exceeds 65535")?;
            return Ok((Count::Literal(value), &input[digits..]));
        }
        Ok((Count::Absent, input))
    }

    fn finish(
        mut self,
        literal: String,
        mut pieces: Vec<Piece>,
        start: usize,
        append_display_literal: impl FnMut(u16, &mut Option<String>) -> bool,
    ) -> Result<Encoding> {
        if self.operands.is_empty() {
            return Ok(Encoding::Literal(literal));
        }
        if start < literal.len() {
            pieces.push(Piece::Literal(start..literal.len()));
        }
        let static_operands = match fold_display_literals(&pieces, &literal, append_display_literal)
        {
            LiteralFold::Text(folded) => return Ok(Encoding::Folded(folded)),
            LiteralFold::StaticOperands => true,
            LiteralFold::Dynamic => false,
        };
        let mut descriptors = Vec::new();
        for (index, operand) in self.operands.iter_mut().enumerate() {
            operand.first_descriptor =
                u16::try_from(descriptors.len()).map_err(|_| "too many format descriptors")?;
            for formatter in Formatter::ALL
                .into_iter()
                .filter(|formatter| operand.formatters & formatter.bit() != 0)
            {
                descriptors.push(Descriptor {
                    operand: u16::try_from(index).map_err(|_| "too many format operands")?,
                    formatter,
                });
            }
        }
        if descriptors.len() > u16::MAX as usize + 1 {
            return Err("too many format descriptors");
        }
        let mut bytes = Vec::new();
        let mut next = 0;
        for piece in pieces {
            match piece {
                Piece::Literal(range) => encode_literal(&literal[range], &mut bytes)?,
                Piece::Placeholder(placeholder) => {
                    placeholder.encode(&self.operands, &mut bytes, &mut next)?;
                }
            }
        }
        bytes.push(0);
        Ok(Encoding::Template {
            bytes,
            descriptors,
            captures: self.captures,
            static_operands,
        })
    }
}

fn fold_display_literals(
    pieces: &[Piece],
    literal: &str,
    mut append: impl FnMut(u16, &mut Option<String>) -> bool,
) -> LiteralFold {
    let mut output = Some(String::new());
    for piece in pieces {
        match piece {
            Piece::Literal(range) => {
                if let Some(output) = &mut output {
                    output.push_str(&literal[range.clone()]);
                }
            }
            Piece::Placeholder(placeholder)
                if matches!(placeholder.value.formatter, Formatter::Display)
                    && placeholder.flags == DEFAULT_FLAGS
                    && append(placeholder.value.operand, &mut output) => {}
            Piece::Placeholder(_) => return LiteralFold::Dynamic,
        }
    }
    output.map_or(LiteralFold::StaticOperands, LiteralFold::Text)
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    name != "_" && chars.next().is_some_and(is_start) && chars.all(is_continue)
}

fn alignment(input: &str) -> (&str, u32) {
    let align = |ch| match ch {
        '<' => Some(0),
        '>' => Some(1),
        '^' => Some(2),
        _ => None,
    };
    let mut chars = input.chars();
    if let Some(first) = chars.next() {
        if let Some(value) = chars.next().and_then(align) {
            return (chars.as_str(), value << 29 | first as u32);
        }
        if let Some(value) = align(first) {
            return (&input[first.len_utf8()..], value << 29 | ' ' as u32);
        }
    }
    (input, DEFAULT_FLAGS)
}

fn encode_literal(mut literal: &str, bytes: &mut Vec<u8>) -> Result<()> {
    while !literal.is_empty() {
        let end = literal.floor_char_boundary(literal.len().min(u16::MAX as usize));
        let (piece, rest) = literal.split_at(end);
        let [lo, hi] = u16::try_from(end)
            .map_err(|_| "format literal chunk exceeds 16 bits")?
            .to_le_bytes();
        if end < 128 {
            bytes.push(lo);
        } else {
            bytes.extend([0x80, lo, hi]);
        }
        bytes.extend(piece.as_bytes());
        literal = rest;
    }
    Ok(())
}

impl Placeholder {
    fn encode(self, operands: &[Operand], bytes: &mut Vec<u8>, next: &mut usize) -> Result<()> {
        // The encoding is documented by the producer's fmt::Arguments lang item.
        let position = bytes.len();
        bytes.push(0xC0);
        let mut header = 0xC0;
        if self.flags != DEFAULT_FLAGS {
            header |= 1;
            bytes.extend(self.flags.to_le_bytes());
        }
        for (count, flags) in [(self.width, (2, 16)), (self.precision, (4, 32))] {
            let value = match count {
                Count::Absent => continue,
                Count::Literal(value) => value,
                Count::Argument(operand) => {
                    header |= flags.1;
                    Descriptor {
                        operand,
                        formatter: Formatter::Count,
                    }
                    .index(operands)?
                }
            };
            header |= flags.0;
            bytes.extend(value.to_le_bytes());
        }
        let index = self.value.index(operands)?;
        if index as usize != *next {
            header |= 8;
            bytes.extend(index.to_le_bytes());
        }
        *next = index as usize + 1;
        bytes[position] = header;
        Ok(())
    }
}
