use std::borrow::Cow;

use super::Literal;
use super::StringKind;
use super::number::{Decimal, FloatType, IntType, Integer};
use crate::lexer::Lexed;
use crate::source::Relocation;
use crate::source::{Diagnostic, Missing, Source, Span, output_index};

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
        let result = self.decode_entry(source, lexed, start);
        if result.is_err() {
            self.decoded.truncate(start);
        }
        result
    }

    fn decode_entry(
        &mut self,
        source: &Source,
        lexed: Lexed,
        start: usize,
    ) -> Result<Option<u32>, Diagnostic> {
        let overflow = |_| Diagnostic {
            offset: lexed.token.span.start,
            message: "literal table exceeds index limit",
        };
        let Some(value) = super::decode_with_pool(source, lexed, Some(&mut self.decoded))? else {
            return Ok(None);
        };
        let id = u32::try_from(self.entries.len()).map_err(overflow)?;
        let mut store = |entry| -> Result<Entry, Diagnostic> {
            let index = u32::try_from(self.extended.len()).map_err(overflow)?;
            self.extended.push(entry);
            Ok(Entry::Extended(index))
        };
        let entry = match value {
            Literal::Integer(integer) => {
                if let Ok(value) = u32::try_from(integer.magnitude()) {
                    Entry::Integer(value, integer.suffix)
                } else {
                    store(Extended::Integer(integer))?
                }
            }
            Literal::Character(ch) => Entry::Character(ch),
            Literal::Byte(byte) => Entry::Byte(byte),
            Literal::Boolean(value) => Entry::Boolean(value),
            Literal::Float { decimal, suffix } => {
                let payload = Self::payload(source, decimal.spelling().as_bytes(), start)
                    .map_err(overflow)?;
                store(Extended::Decimal(payload, suffix))?
            }
            Literal::String(kind, bytes) => {
                let payload = Self::payload(source, &bytes, start).map_err(overflow)?;
                store(Extended::String(payload, kind))?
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
                    // Decimal payloads come from Decimal::spelling, including when pooled.
                    let Ok(text) = std::str::from_utf8(self.bytes(source, payload)) else {
                        unreachable!("invalid decimal storage at literal {id}");
                    };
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
        let id = crate::arena_index::offset(self.entries.len());
        self.entries.push(Entry::Boolean(value));
        id
    }

    pub(crate) fn push_u32(&mut self, value: u32) -> u32 {
        let id = crate::arena_index::offset(self.entries.len());
        self.entries.push(Entry::Integer(value, Some(IntType::U32)));
        id
    }

    pub(crate) fn push_string(&mut self, kind: StringKind, bytes: &[u8]) -> u32 {
        let start = crate::arena_index::offset(self.decoded.len());
        self.decoded.extend_from_slice(bytes);
        let span = Span {
            start,
            end: crate::arena_index::offset(self.decoded.len()),
        };
        let index = crate::arena_index::offset(self.extended.len());
        self.extended
            .push(Extended::String(Payload { span, pooled: true }, kind));
        let id = crate::arena_index::offset(self.entries.len());
        self.entries.push(Entry::Extended(index));
        id
    }

    pub(crate) fn install(
        &mut self,
        source: &Self,
        id: u32,
        relocation: Relocation,
    ) -> Result<u32, Missing> {
        let value = match source.entries[id as usize] {
            Entry::Extended(index) => {
                let payload =
                    |destination: &mut Self, value: &Payload| -> Result<Payload, Missing> {
                        let span = if value.pooled {
                            let start = output_index(destination.decoded.len())?;
                            destination.decoded.extend_from_slice(
                                &source.decoded[value.span.start as usize..value.span.end as usize],
                            );
                            Span {
                                start,
                                end: output_index(destination.decoded.len())?,
                            }
                        } else {
                            relocation.span(value.span)
                        };
                        Ok(Payload {
                            span,
                            pooled: value.pooled,
                        })
                    };
                let value = match &source.extended[index as usize] {
                    Extended::Integer(integer) => {
                        Extended::Integer(Integer::new(integer.magnitude(), integer.suffix))
                    }
                    Extended::Decimal(value, suffix) => {
                        Extended::Decimal(payload(self, value)?, *suffix)
                    }
                    Extended::String(value, kind) => Extended::String(payload(self, value)?, *kind),
                };
                let next = output_index(self.extended.len())?;
                self.extended.push(value);
                Entry::Extended(next)
            }
            value => value,
        };
        let index = output_index(self.entries.len())?;
        self.entries.push(value);
        Ok(index)
    }

    #[cfg(test)]
    pub(crate) fn metrics(&self) -> (usize, usize, usize) {
        (self.entries.len(), self.extended.len(), self.decoded.len())
    }

    fn payload(
        source: &Source,
        bytes: &[u8],
        pool_start: usize,
    ) -> Result<Payload, std::num::TryFromIntError> {
        let origin = source.text().as_ptr() as usize;
        let borrowed = (bytes.as_ptr() as usize)
            .checked_sub(origin)
            .filter(|start| {
                start
                    .checked_add(bytes.len())
                    .is_some_and(|end| end <= source.len() as usize)
            });
        // The range is either inside the source or was just appended to
        // the pool. In both cases the end fits in the allocation's size.
        let start = borrowed.unwrap_or(pool_start);
        Ok(Payload {
            span: Span {
                start: u32::try_from(start)?,
                end: u32::try_from(start + bytes.len())?,
            },
            pooled: borrowed.is_none(),
        })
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
