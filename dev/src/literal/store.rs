use std::borrow::Cow;

use super::Literal;
use super::StringKind;
use super::number::{Decimal, FloatType, IntType, Integer};
use crate::lexer::Lexed;
use crate::source::Relocation;
use crate::source::{Diagnostic, Source, Span};

#[derive(Clone, Copy)]
enum Entry {
    Integer(u32, Option<IntType>),
    Character(char),
    Byte(u8),
    Boolean(bool),
    Extended(u32),
}

#[derive(Clone)]
struct Payload {
    span: Span,
    pooled: bool,
}

#[derive(Clone)]
enum Extended {
    Integer(Integer),
    Decimal(Payload, Option<FloatType>),
    String(Payload, StringKind),
}

#[derive(Default)]
pub(crate) struct Store {
    entries: Vec<Entry>,
    extended: Vec<Extended>,
    decoded: Vec<u8>,
}

pub(crate) struct StoreCheckpoint {
    entries: usize,
    extended: usize,
    decoded: usize,
}

impl Store {
    pub(crate) fn checkpoint(&self) -> StoreCheckpoint {
        StoreCheckpoint {
            entries: self.entries.len(),
            extended: self.extended.len(),
            decoded: self.decoded.len(),
        }
    }

    pub(crate) fn copy_prefix(&self, end: &StoreCheckpoint) -> Self {
        Self {
            entries: self.entries[..end.entries].to_vec(),
            extended: self.extended[..end.extended].to_vec(),
            decoded: self.decoded[..end.decoded].to_vec(),
        }
    }

    pub(crate) fn decode(
        &mut self,
        source: &Source,
        lexed: Lexed,
    ) -> Result<Option<u32>, Diagnostic> {
        let start = self.decoded.len();
        let value = match super::decode_with_pool(source, lexed, Some(&mut self.decoded)) {
            Ok(Some(value)) => value,
            Ok(None) => return Ok(None),
            Err(error) => {
                self.decoded.truncate(start);
                return Err(error);
            }
        };
        let id = self.entries.len() as u32;
        let entry = match value {
            Literal::Integer(ref integer) if integer.magnitude() <= u128::from(u32::MAX) => {
                Entry::Integer(integer.magnitude() as u32, integer.suffix)
            }
            Literal::Character(ch) => Entry::Character(ch),
            Literal::Byte(byte) => Entry::Byte(byte),
            Literal::Boolean(value) => Entry::Boolean(value),
            value => {
                let extended = match value {
                    Literal::Integer(integer) => Extended::Integer(integer),
                    Literal::Float { decimal, suffix } => {
                        let payload = Self::payload(source, decimal.spelling().as_bytes(), start);
                        Extended::Decimal(payload, suffix)
                    }
                    Literal::String(kind, bytes) => {
                        let payload = Self::payload(source, &bytes, start);
                        Extended::String(payload, kind)
                    }
                    _ => unreachable!(),
                };
                let index = self.extended.len() as u32;
                self.extended.push(extended);
                Entry::Extended(index)
            }
        };
        self.entries.push(entry);
        Ok(Some(id))
    }

    pub(crate) fn with<T>(
        &self,
        source: &Source,
        id: u32,
        use_value: impl FnOnce(&Literal<'_>) -> T,
    ) -> T {
        let value = match self.entries[id as usize] {
            Entry::Integer(magnitude, suffix) => {
                Literal::Integer(Integer::new(u128::from(magnitude), suffix))
            }
            Entry::Character(ch) => Literal::Character(ch),
            Entry::Byte(byte) => Literal::Byte(byte),
            Entry::Boolean(value) => Literal::Boolean(value),
            Entry::Extended(index) => match &self.extended[index as usize] {
                Extended::Integer(integer) => {
                    Literal::Integer(Integer::new(integer.magnitude(), integer.suffix))
                }
                Extended::Decimal(payload, suffix) => {
                    let text = std::str::from_utf8(self.bytes(source, payload)).unwrap();
                    Literal::Float {
                        decimal: Decimal(Cow::Borrowed(text)),
                        suffix: *suffix,
                    }
                }
                Extended::String(payload, kind) => {
                    Literal::String(*kind, Cow::Borrowed(self.bytes(source, payload)))
                }
            },
        };
        use_value(&value)
    }

    pub(crate) fn push_boolean(&mut self, value: bool) -> u32 {
        let id = self.entries.len() as u32;
        self.entries.push(Entry::Boolean(value));
        id
    }

    pub(crate) fn push_u32(&mut self, value: u32) -> u32 {
        let id = self.entries.len() as u32;
        self.entries.push(Entry::Integer(value, Some(IntType::U32)));
        id
    }

    pub(crate) fn push_string(&mut self, kind: StringKind, bytes: &[u8]) -> u32 {
        let start = self.decoded.len() as u32;
        self.decoded.extend_from_slice(bytes);
        let span = Span {
            start,
            end: self.decoded.len() as u32,
        };
        let index = self.extended.len() as u32;
        self.extended
            .push(Extended::String(Payload { span, pooled: true }, kind));
        let id = self.entries.len() as u32;
        self.entries.push(Entry::Extended(index));
        id
    }

    pub(crate) fn install(&mut self, source: &Self, id: u32, relocation: Relocation) -> u32 {
        let value = match source.entries[id as usize] {
            Entry::Extended(index) => {
                let payload = |destination: &mut Self, value: &Payload| {
                    let span = if value.pooled {
                        let start = destination.decoded.len() as u32;
                        destination.decoded.extend_from_slice(
                            &source.decoded[value.span.start as usize..value.span.end as usize],
                        );
                        Span {
                            start,
                            end: destination.decoded.len() as u32,
                        }
                    } else {
                        relocation.span(value.span)
                    };
                    Payload {
                        span,
                        pooled: value.pooled,
                    }
                };
                let value = match &source.extended[index as usize] {
                    Extended::Integer(integer) => {
                        Extended::Integer(Integer::new(integer.magnitude(), integer.suffix))
                    }
                    Extended::Decimal(value, suffix) => {
                        Extended::Decimal(payload(self, value), *suffix)
                    }
                    Extended::String(value, kind) => Extended::String(payload(self, value), *kind),
                };
                let next = self.extended.len() as u32;
                self.extended.push(value);
                Entry::Extended(next)
            }
            value => value,
        };
        let index = self.entries.len() as u32;
        self.entries.push(value);
        index
    }

    #[cfg(test)]
    pub(crate) fn metrics(&self) -> (usize, usize, usize) {
        (self.entries.len(), self.extended.len(), self.decoded.len())
    }

    fn payload(source: &Source, bytes: &[u8], pool_start: usize) -> Payload {
        let origin = source.text().as_ptr() as usize;
        if let Some(start) = (bytes.as_ptr() as usize).checked_sub(origin)
            && let Some(end) = start.checked_add(bytes.len())
            && end <= source.len() as usize
        {
            return Payload {
                span: Span {
                    start: start as u32,
                    end: end as u32,
                },
                pooled: false,
            };
        }
        // The decoder appends this literal's decoded bytes as one range.
        Payload {
            span: Span {
                start: u32::try_from(pool_start).expect("literal pool offset"),
                end: u32::try_from(pool_start + bytes.len()).expect("literal pool offset"),
            },
            pooled: true,
        }
    }

    fn bytes<'a>(&'a self, source: &'a Source, payload: &Payload) -> &'a [u8] {
        let storage = if payload.pooled {
            &self.decoded
        } else {
            source.text().as_bytes()
        };
        &storage[payload.span.start as usize..payload.span.end as usize]
    }
}
