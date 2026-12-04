//! Procedural bang macros: the session's procedural-macro crates, the run of
//! one entry in its host, and the host's callbacks.
//!
//! The host speaks only the protocol in `expand::procedural::codec`. The
//! compilation answers every callback from its own lexer and span table, so a
//! macro never sees compiler state beyond the spans it was given.
use super::super::{
    Body, Definition, Engine, Error, ExpansionId, FileId, Location, ModuleId, Scope, Sources,
    SyntaxContextId, Transparency, Visit,
};
use super::{
    lexing, reentry,
    trees::{self, SpanRow},
};
use crate::{
    expand::{
        builtin::BuiltinKind,
        macros::input::Input,
        procedural::{
            EntryKind,
            codec::{self, Bound, Reader, Spaced, Writer, call, notify, tag},
        },
        stream::Stream,
    },
    syntax::token_tree::Span,
};

/// The most callbacks one expansion may make.
const MAX_CALLBACKS: usize = 1 << 20;

/// One entry run: where it was invoked, what it receives and the expansion
/// its output belongs to.
#[derive(Clone, Copy)]
pub(in crate::resolve::expansion) struct Request<'a> {
    pub(in crate::resolve::expansion) file: FileId,
    /// The call site's syntax context.
    pub(in crate::resolve::expansion) call_site: SyntaxContextId,
    /// The invocation's own span: the call, attribute or derive.
    pub(in crate::resolve::expansion) original: Span,
    pub(in crate::resolve::expansion) definition: usize,
    pub(in crate::resolve::expansion) context: ExpansionId,
    pub(in crate::resolve::expansion) input: &'a [crate::lex::token::Token],
    /// An attribute entry's arguments.
    pub(in crate::resolve::expansion) attribute: Option<&'a [crate::lex::token::Token]>,
}

impl<S: Sources> Engine<'_, S> {
    /// Bind each procedural-macro crate the session names, and make one
    /// definition per entry.
    pub(in crate::resolve::expansion) fn import_procedural(&mut self) -> Result<(), Error> {
        let config = self.config;
        for (krate, named) in config.procedural_crates().iter().enumerate() {
            let entries = self.paths.procedural_crate(
                &mut self.loader.package,
                &named.alias,
                &named.interface,
            )?;
            for (entry, (id, declared)) in entries
                .into_iter()
                .zip(&named.interface.entries)
                .enumerate()
            {
                let kind = match declared.kind {
                    EntryKind::Bang => BuiltinKind::Bang,
                    EntryKind::Attribute => BuiltinKind::Attribute,
                    EntryKind::Derive { .. } => BuiltinKind::Derive,
                };
                let name = self
                    .loader
                    .package
                    .names
                    .intern(&declared.name)
                    .map_err(|message| Error::at(FileId(0), 0, message))?;
                let index = self.definitions.len();
                self.definitions.push(Definition {
                    node: None,
                    module: ModuleId(0),
                    name,
                    body: Body::Procedural { krate, entry, kind },
                    context: SyntaxContextId::ROOT,
                    introduction: ExpansionId(0),
                    preceding_scope: Scope::ROOT,
                    local_inner_macros: false,
                    edition: named.interface.edition,
                    edition_panic: false,
                    header: None,
                });
                self.paths.imported_macro(id, index, kind);
            }
        }
        Ok(())
    }

    /// Run a bang entry on the call's input; the output stream as the
    /// expansion `context` introduces it.
    pub(in crate::resolve::expansion) fn run_procedural(
        &mut self,
        visit: Visit,
        file: FileId,
        definition: usize,
        context: ExpansionId,
        input: &Input,
    ) -> Result<Stream, Error> {
        let original = self
            .loader
            .package
            .unit(file)
            .configured
            .ast
            .node(visit.node)
            .span;
        let call_site =
            crate::resolve::unit::contexts::callee(&self.loader.package.units, file, visit.node)?;
        self.run_entry(&Request {
            file,
            call_site,
            original,
            definition,
            context,
            input: &input.tokens,
            attribute: None,
        })
    }

    /// Run any entry: a bang or derive entry on its input, an attribute
    /// entry on its item and attribute arguments.
    pub(in crate::resolve::expansion) fn run_entry(
        &mut self,
        request: &Request<'_>,
    ) -> Result<Stream, Error> {
        let Request {
            file,
            call_site,
            original,
            definition,
            context,
            input,
            attribute,
        } = *request;
        let Body::Procedural { krate, entry, kind } = self.definitions[definition].body else {
            return Err(Error::at(file, 0, "definition is not procedural"));
        };
        let at = |message: &str| Error::at(file, original.start, message);
        let edition = Some(self.definitions[definition].edition);
        let location = Location {
            file,
            span: original,
        };
        let mut globals = [0; 3];
        for (slot, mode) in [
            Transparency::Opaque,
            Transparency::Transparent,
            Transparency::SemiOpaque,
        ]
        .into_iter()
        .enumerate()
        {
            let context = self
                .loader
                .package
                .marks
                .apply(SyntaxContextId::ROOT, context, mode, call_site)
                .map_err(at)?;
            globals[slot] = self
                .procedural_spans
                .push(SpanRow {
                    location,
                    context,
                    edition,
                    crate_root: None,
                })
                .map_err(at)?;
        }
        let shared = trees::Shared {
            package: &self.loader.package,
            registry: &self.captures,
            sites: &self.procedural_sites,
        };
        let mut converted = trees::invocation(shared, &mut self.procedural_spans, file, input)?;
        let arguments = attribute
            .map(|tokens| trees::invocation(shared, &mut self.procedural_spans, file, tokens))
            .transpose()?;
        let mut frame = Writer::new(tag::EXPAND);
        frame.word(u32::try_from(entry).map_err(|_| at("entry index overflows"))?);
        frame.byte(match kind {
            BuiltinKind::Bang => codec::kind::BANG,
            BuiltinKind::Attribute => codec::kind::ATTRIBUTE,
            BuiltinKind::Derive => codec::kind::DERIVE,
        });
        for span in globals {
            frame.word(span);
        }
        frame.stream(&converted.trees).map_err(at)?;
        if let Some(arguments) = arguments {
            frame.stream(&arguments.trees).map_err(at)?;
            converted.captures.extend(arguments.captures);
            converted.captures.sort_unstable();
            converted.captures.dedup();
        }
        let frame = frame.finish().map_err(at)?;
        self.send(krate, &frame).map_err(|message| at(&message))?;
        let output = self.exchange(krate, globals[1], file, original)?;
        let mut stream = reentry::output(
            &output,
            &self.procedural_spans,
            context,
            (&converted.captures, &self.captures),
            &self.loader.package,
        )
        .map_err(at)?;
        self.captures
            .forward(&mut stream)
            .map_err(|e| Error::at(file, original.start, e.message))?;
        Ok(stream)
    }

    fn send(&mut self, krate: usize, frame: &[u8]) -> Result<(), String> {
        self.loader
            .procedural()
            .ok_or("this compilation runs no procedural-macro host")?
            .send(krate, frame)
    }

    /// Answer the host until it returns the entry's output.
    fn exchange(
        &mut self,
        krate: usize,
        call_site: u32,
        file: FileId,
        original: Span,
    ) -> Result<Vec<Spaced>, Error> {
        let at = |message: &str| Error::at(file, original.start, message);
        let config = self.config;
        let name = &config.procedural_crates()[krate].interface.crate_name;
        let failed = |message: &str| {
            Error::at(
                file,
                original.start,
                format!("proc macro `{name}` failed: {message}"),
            )
        };
        let mut errors = Vec::new();
        self.procedural_lexing = None;
        for _ in 0..MAX_CALLBACKS {
            let payload = self
                .loader
                .procedural()
                .ok_or_else(|| at("this compilation runs no procedural-macro host"))?
                .receive(krate)
                .map_err(|message| failed(&message))?;
            let (frame, mut reader) = Reader::new(&payload).map_err(failed)?;
            match frame {
                tag::CALL => {
                    let reply = self
                        .callback(&mut reader, call_site)
                        .and_then(|reply| reader.end().map(|()| reply))
                        .map_err(failed)?;
                    self.send(krate, &reply)
                        .map_err(|message| failed(&message))?;
                }
                tag::NOTIFY => {
                    if reader.byte().map_err(failed)? == notify::DIAGNOSTIC {
                        let diagnostic = reader.diagnostic().map_err(failed)?;
                        if diagnostic.level == 0 {
                            errors.push(diagnostic);
                        }
                    }
                }
                tag::RESULT => {
                    let output = if reader.flag().map_err(failed)? {
                        let message = reader.optional_text().map_err(failed)?;
                        Err(message)
                    } else {
                        Ok(reader.stream().map_err(failed)?)
                    };
                    reader.end().map_err(failed)?;
                    if let Some(message) = self.procedural_lexing.take() {
                        return Err(at(&message));
                    }
                    if let Some(error) = errors.first() {
                        return Err(self.diagnostic_error(error, file, original));
                    }
                    return output.map_err(|message| panicked(file, original, message.as_deref()));
                }
                tag::PANIC => {
                    let message = reader.optional_text().map_err(failed)?;
                    if let Some(lexing) = self.procedural_lexing.take() {
                        return Err(at(&lexing));
                    }
                    return Err(panicked(file, original, message.as_deref()));
                }
                _ => return Err(failed("the host sent an unknown frame")),
            }
        }
        Err(failed("the macro made too many callbacks"))
    }

    fn diagnostic_error(
        &self,
        diagnostic: &codec::Diagnostic,
        file: FileId,
        original: Span,
    ) -> Error {
        let location = diagnostic
            .spans
            .first()
            .and_then(|&span| self.procedural_spans.get(span).ok())
            .map_or(
                Location {
                    file,
                    span: original,
                },
                |row| row.location,
            );
        Error::at(
            location.file,
            location.span.start,
            diagnostic.message.clone(),
        )
    }

    /// One callback's reply frame.
    fn callback(&mut self, request: &mut Reader<'_>, call_site: u32) -> codec::Result<Vec<u8>> {
        let mut reply = Writer::new(tag::REPLY);
        let method = request.byte()?;
        match method {
            call::FROM_STR => {
                let text = request.text()?;
                match lexing::stream(&text, call_site) {
                    Ok(trees) => {
                        reply.flag(false);
                        reply.stream(&trees)?;
                    }
                    Err(message) => {
                        // The macro sees the error, and the invocation fails
                        // with it whatever the macro does next, as in rustc.
                        self.procedural_lexing.get_or_insert_with(|| {
                            format!("{message} in text lexed by `from_str`")
                        });
                        reply.flag(true);
                        reply.text(message)?;
                    }
                }
            }
            call::LITERAL_FROM_STR => {
                let text = request.text()?;
                match lexing::literal(&text, call_site) {
                    Ok(literal) => {
                        reply.flag(false);
                        reply.literal(&literal)?;
                    }
                    Err(message) => {
                        reply.flag(true);
                        reply.text(message)?;
                    }
                }
            }
            call::IDENT => {
                let text = request.text()?;
                match lexing::identifier(&text) {
                    Some(symbol) => {
                        reply.flag(false);
                        reply.text(&symbol)?;
                    }
                    None => reply.flag(true),
                }
            }
            call::TO_STRING => {
                let trees = request.stream()?;
                reply.text(&reentry::print(&trees, &self.procedural_spans)?)?;
            }
            call::JOIN | call::RESOLVED_AT => {
                let (first, second) = (request.word()?, request.word()?);
                if method == call::JOIN {
                    let joined = trees::join(&mut self.procedural_spans, first, second)?;
                    reply.optional_span(Some(joined));
                } else {
                    let (row, at) = (
                        self.procedural_spans.get(first)?,
                        self.procedural_spans.get(second)?,
                    );
                    reply.word(self.procedural_spans.push(SpanRow {
                        context: at.context,
                        edition: at.edition,
                        ..row
                    })?);
                }
            }
            call::SUBSPAN => {
                let span = request.word()?;
                let (start, end) = (request.bound()?, request.bound()?);
                reply.optional_span(self.subspan(span, start, end)?);
            }
            _ => {
                let span = request.word()?;
                self.span_query(method, span, &mut reply)?;
            }
        }
        reply.finish()
    }

    fn span_query(&mut self, method: u8, span: u32, reply: &mut Writer) -> codec::Result<()> {
        let row = self.procedural_spans.get(span)?;
        let package = &self.loader.package;
        let physical = physical(package, row.location);
        match method {
            call::DEBUG => reply.text(&format!(
                "bytes({}..{})",
                row.location.span.start, row.location.span.end
            ))?,
            call::PARENT => reply.optional_span(None),
            call::SOURCE => reply.word(span),
            call::BYTE_RANGE => {
                let range = physical.map_or(row.location.span, |location| location.span);
                reply.wide(u64::from(range.start));
                reply.wide(u64::from(range.end));
            }
            call::START | call::END => {
                let offset = if method == call::START {
                    row.location.span.start
                } else {
                    row.location.span.end
                };
                reply.word(self.procedural_spans.push(SpanRow {
                    location: Location {
                        file: row.location.file,
                        span: Span {
                            start: offset,
                            end: offset,
                        },
                    },
                    ..row
                })?);
            }
            call::LINE | call::COLUMN => {
                let position = physical.and_then(|location| {
                    package
                        .unit(location.file)
                        .source
                        .position(location.span.start)
                        .ok()
                });
                let value = position.map_or(1, |position| {
                    if method == call::LINE {
                        position.line
                    } else {
                        position.column
                    }
                });
                reply.wide(u64::from(value));
            }
            call::FILE | call::LOCAL_FILE => {
                let path = physical.map(|location| {
                    package.file_paths[location.file.0 as usize]
                        .display()
                        .to_string()
                });
                if method == call::FILE {
                    reply.text(path.as_deref().unwrap_or("<generated>"))?;
                } else {
                    reply.optional_text(path.as_deref())?;
                }
            }
            call::SOURCE_TEXT => {
                let text = physical.and_then(|location| {
                    package
                        .unit(location.file)
                        .source
                        .text()
                        .get(location.span.start as usize..location.span.end as usize)
                });
                reply.optional_text(text)?;
            }
            _ => return Err("unknown callback"),
        }
        Ok(())
    }

    fn subspan(&mut self, span: u32, start: Bound, end: Bound) -> codec::Result<Option<u32>> {
        let row = self.procedural_spans.get(span)?;
        let length = u64::from(row.location.span.end - row.location.span.start);
        let first = match start {
            Bound::Included(value) => Some(value),
            Bound::Excluded(value) => value.checked_add(1),
            Bound::Unbounded => Some(0),
        };
        let last = match end {
            Bound::Included(value) => value.checked_add(1),
            Bound::Excluded(value) => Some(value),
            Bound::Unbounded => Some(length),
        };
        let (Some(first), Some(last)) = (first, last) else {
            return Ok(None);
        };
        if first > last || last > length {
            return Ok(None);
        }
        let base = row.location.span.start;
        let offset = |value: u64| u32::try_from(value).map(|value| base + value);
        let (Ok(start), Ok(end)) = (offset(first), offset(last)) else {
            return Ok(None);
        };
        self.procedural_spans
            .push(SpanRow {
                location: Location {
                    file: row.location.file,
                    span: Span { start, end },
                },
                ..row
            })
            .map(Some)
    }
}

fn panicked(file: FileId, original: Span, message: Option<&str>) -> Error {
    Error::at(
        file,
        original.start,
        message.map_or_else(
            || "proc macro panicked".to_owned(),
            |message| format!("proc macro panicked: {message}"),
        ),
    )
}

/// The physical source location a span stands for, through expansion
/// origins. Within a copied token of unchanged length a span keeps its
/// offsets, so one character of an operator maps to that character; an
/// empty span at a token's end stays at that end.
fn physical(package: &super::super::Package, mut location: Location) -> Option<Location> {
    for _ in 0..64 {
        let Span { start, end } = location.span;
        if (end as usize) <= package.unit(location.file).source.physical_len() {
            return Some(location);
        }
        let origin = package.origin(location.file, start).or_else(|| {
            (start == end)
                .then(|| start.checked_sub(1))
                .flatten()
                .and_then(|probe| package.origin(location.file, probe))
        })?;
        let (generated, original) = (origin.generated, origin.original);
        let same = generated.end - generated.start == original.span.end - original.span.start;
        // Otherwise a span covers the whole original, and an empty one sits
        // at the end it is nearer.
        let map = |offset: u32, closing: bool| {
            if same {
                original.span.start + offset.clamp(generated.start, generated.end) - generated.start
            } else if closing {
                original.span.end
            } else {
                original.span.start
            }
        };
        let at_end = start == end && start >= generated.end;
        location = Location {
            file: original.file,
            span: Span {
                start: map(start, at_end),
                end: map(end, start != end || at_end),
            },
        };
    }
    None
}
