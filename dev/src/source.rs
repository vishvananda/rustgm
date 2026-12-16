use crate::on_demand::OnDemand;
use std::fmt;

use crate::edition::Edition;

pub(crate) type Offset = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) start: Offset,
    pub(crate) end: Offset,
}

#[derive(Clone, Copy)]
pub(crate) struct Relocation {
    pub(crate) from: Offset,
    pub(crate) to: Offset,
}

impl Relocation {
    pub(crate) fn offset(self, offset: Offset) -> Offset {
        // A span may start before the relocation anchor. Apply the net
        // displacement in a wider signed type before checking either bound.
        let moved = i64::from(offset) + i64::from(self.to) - i64::from(self.from);
        let Ok(moved) = Offset::try_from(moved) else {
            unreachable!("relocated source offset {moved} is outside the file");
        };
        moved
    }

    pub(crate) fn span(self, span: Span) -> Span {
        Span {
            start: self.offset(span.start),
            end: self.offset(span.end),
        }
    }
}

/// A required fact was absent after its producing phase completed.
/// Carry only a static description on the successful path through `ok_or`.
#[derive(Debug)]
pub(crate) struct Missing(pub(crate) &'static str);

impl fmt::Display for Missing {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "missing compiler fact: {}", self.0)
    }
}

impl std::error::Error for Missing {}

impl From<Missing> for std::io::Error {
    fn from(missing: Missing) -> Self {
        Self::other(missing)
    }
}

/// Table identifiers and lengths in the output protocols are 32-bit.
pub(crate) fn output_index(index: usize) -> Result<u32, Missing> {
    u32::try_from(index).map_err(|_| Missing("representable output index"))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Diagnostic {
    pub(crate) offset: Offset,
    pub(crate) message: &'static str,
}

pub(crate) struct Source {
    text: String,
    edition: Edition,
    token_editions: OnDemand<Vec<(Span, Edition)>>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum SourceError {
    InvalidUtf8(usize),
    TooLong,
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUtf8(offset) => write!(f, "invalid UTF-8 at byte {offset}"),
            Self::TooLong => write!(f, "source exceeds {} normalized bytes", Offset::MAX),
        }
    }
}

impl Source {
    pub(crate) fn from_bytes(bytes: Vec<u8>) -> Result<Self, SourceError> {
        Self::from_bytes_in(bytes, Edition::default())
    }

    pub(crate) fn from_bytes_in(bytes: Vec<u8>, edition: Edition) -> Result<Self, SourceError> {
        let original = String::from_utf8(bytes)
            .map_err(|error| SourceError::InvalidUtf8(error.utf8_error().valid_up_to()))?;
        let text = normalize_newlines(original)?;
        if text.len() > Offset::MAX as usize {
            return Err(SourceError::TooLong);
        }
        Ok(Self {
            text,
            edition,
            token_editions: OnDemand::default(),
        })
    }

    pub(crate) fn edition(&self) -> Edition {
        self.edition
    }

    pub(crate) fn token_edition(&self, at: Offset) -> Edition {
        let Some(editions) = self.token_editions.get() else {
            return self.edition;
        };
        let end = editions.partition_point(|&(span, _)| span.start <= at);
        if end != 0 && at < editions[end - 1].0.end {
            editions[end - 1].1
        } else {
            self.edition
        }
    }

    pub(crate) fn record_token_edition(&mut self, span: Span, edition: Edition) {
        if edition != self.edition {
            self.token_editions.ensure().push((span, edition));
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn len(&self) -> Offset {
        crate::arena_index::offset(self.text.len())
    }

    pub(crate) fn spelling(&self, span: Span) -> &str {
        &self.text[span.start as usize..span.end as usize]
    }

    pub(crate) fn prefix(&self, end: Offset) -> Self {
        Self {
            text: self.text[..end as usize].to_owned(),
            edition: self.edition,
            token_editions: OnDemand::default(),
        }
    }

    pub(crate) fn append(&mut self, text: &str) -> Result<Span, Diagnostic> {
        let start = self.len();
        let end = Offset::try_from(text.len())
            .ok()
            .and_then(|len| start.checked_add(len))
            .ok_or(Diagnostic {
                offset: start,
                message: "expanded source exceeds offset limit",
            })?;
        self.text.push_str(text);
        Ok(Span { start, end })
    }

    pub(crate) fn copy_span(&mut self, span: Span) -> Result<Span, Diagnostic> {
        let start = self.len();
        let end = start.checked_add(span.end - span.start).ok_or(Diagnostic {
            offset: start,
            message: "expanded source exceeds offset limit",
        })?;
        self.text
            .extend_from_within(span.start as usize..span.end as usize);
        Ok(Span { start, end })
    }
}

fn normalize_newlines(original: String) -> Result<String, SourceError> {
    let Some(first) = original.find("\r\n") else {
        return Ok(original);
    };

    let mut bytes = original.into_bytes();
    let mut write = first;
    let mut read = first + 1;
    // Search only the unread bytes, so CR CR LF retains its first CR.
    while let Some(distance) = bytes[read..].windows(2).position(|pair| pair == b"\r\n") {
        let cr = read + distance;
        bytes.copy_within(read..cr, write);
        write += distance;
        read = cr + 1;
    }
    bytes.copy_within(read.., write);
    bytes.truncate(write + (bytes.len() - read));
    String::from_utf8(bytes)
        .map_err(|error| SourceError::InvalidUtf8(error.utf8_error().valid_up_to()))
}

// Fragment parsing can enter partway through a generated documentation
// attribute. Its short spelling prefix is followed by the original source
// after the comment. Classified tokens use offsets in this view.
#[derive(Clone, Copy)]
pub(crate) enum Spelling<'source> {
    Physical(&'source Source),
    Projected {
        prefix: &'source Source,
        source: &'source Source,
        origin: Span,
    },
}

impl<'source> Spelling<'source> {
    pub(crate) fn keyword_edition(self, span: Span) -> Edition {
        self.original()
            .token_edition(self.physical_span(span).start)
    }

    pub(crate) fn original(self) -> &'source Source {
        match self {
            Self::Physical(source) | Self::Projected { source, .. } => source,
        }
    }

    pub(crate) fn physical_span(self, span: Span) -> Span {
        let Self::Projected { prefix, origin, .. } = self else {
            return span;
        };
        let boundary = prefix.len();
        Span {
            start: if span.start < boundary {
                origin.start
            } else {
                origin.end + (span.start - boundary)
            },
            end: origin.end + span.end.saturating_sub(boundary),
        }
    }

    pub(crate) fn byte(self, offset: Offset) -> u8 {
        match self {
            Self::Physical(source) => source.text().as_bytes()[offset as usize],
            Self::Projected {
                prefix,
                source,
                origin,
            } => {
                if offset < prefix.len() {
                    prefix.text().as_bytes()[offset as usize]
                } else {
                    source.text().as_bytes()[(origin.end + (offset - prefix.len())) as usize]
                }
            }
        }
    }

    pub(crate) fn snippet(self, span: Span) -> String {
        if let Self::Projected { prefix, .. } = self
            && span.start < prefix.len()
            && prefix.len() < span.end
        {
            let split = prefix.len();
            let mut text = String::with_capacity((span.end - span.start) as usize);
            text.push_str(self.spelling(Span {
                start: span.start,
                end: split,
            }));
            text.push_str(self.spelling(Span {
                start: split,
                end: span.end,
            }));
            text
        } else {
            self.spelling(span).to_owned()
        }
    }

    // Token spans are contained in one side of the view. A syntax span that
    // covers both sides can be mapped back to the source with physical_span.
    pub(crate) fn spelling(self, span: Span) -> &'source str {
        match self {
            Self::Physical(source) => source.spelling(span),
            Self::Projected {
                prefix,
                source,
                origin,
            } => {
                if span.start < prefix.len() {
                    prefix.spelling(span)
                } else {
                    source.spelling(Span {
                        start: origin.end + (span.start - prefix.len()),
                        end: origin.end + (span.end - prefix.len()),
                    })
                }
            }
        }
    }
}
