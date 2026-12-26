use super::{
    Bridge, Context, Expanded, FileId, Graph, HashMap, LineIndex, Location, NameId, Span, builtins,
    io, wire,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hygiene {
    Inherited(Context),
    CallSite(Context),
    Mixed,
    Definition,
}

#[derive(Clone, Copy)]
pub(super) struct Place {
    pub(super) file: Option<FileId>,
    pub(super) span: Span,
    pub(super) hygiene: Hygiene,
    pub(super) ancestor: Context,
    pub(super) edition: crate::edition::Edition,
}

impl Place {
    pub(super) fn in_source(graph: &Graph, expansion: &Expanded, file: FileId, span: Span) -> Self {
        let location = Location {
            file,
            offset: span.start,
        };
        let edition = expansion.origin_edition(graph, location);
        let (start, ancestor) = expansion.physical(location);
        let end = if span.start < span.end {
            // The end of a synthesized token can cover more source than
            // the token's own spelling, as with a desugared doc comment.
            let mut last = Location {
                file,
                offset: span.end - 1,
            };
            while let Some(origin) = expansion.origin(last) {
                let offset = if last.offset + 1 == origin.span.end {
                    origin.source.end.saturating_sub(1).max(origin.source.start)
                } else {
                    origin.source.start
                        + (last.offset - origin.span.start)
                            .min((origin.source.end - origin.source.start).saturating_sub(1))
                };
                last = Location {
                    file: origin.file,
                    offset,
                };
            }
            if start.file == last.file && start.offset <= last.offset {
                last.offset + 1
            } else {
                start.offset + 1
            }
        } else {
            start.offset
        };
        Self {
            file: Some(start.file),
            span: Span {
                start: start.offset,
                end,
            },
            hygiene: Hygiene::Inherited(expansion.context_at(location)),
            ancestor,
            edition,
        }
    }

    pub(super) fn touches(self, next: Self) -> bool {
        self.file == next.file && self.ancestor == next.ancestor && self.span.end == next.span.start
    }
}

pub(super) struct SpanTable {
    places: Vec<Place>,
    pub(super) helpers: HashMap<u32, NameId>,
}

impl SpanTable {
    pub(super) fn new(
        graph: &Graph,
        expansion: &Expanded,
        file: FileId,
        invocation: Span,
        definition: Span,
        macro_edition: crate::edition::Edition,
    ) -> Self {
        let call = Place::in_source(graph, expansion, file, invocation);
        let call_hygiene = match call.hygiene {
            Hygiene::Inherited(context) | Hygiene::CallSite(context) => Hygiene::CallSite(context),
            other => other,
        };
        let places = vec![
            Place {
                file: None,
                span: definition,
                hygiene: Hygiene::Definition,
                ancestor: 0,
                edition: macro_edition,
            },
            Place {
                hygiene: call_hygiene,
                edition: macro_edition,
                ..call
            },
            Place {
                hygiene: Hygiene::Mixed,
                edition: macro_edition,
                ..call
            },
        ];
        Self {
            places,
            helpers: HashMap::default(),
        }
    }

    pub(super) fn get(&self, id: u32) -> io::Result<Place> {
        self.places
            .get(id as usize)
            .copied()
            .ok_or_else(|| wire::invalid("unknown procedural macro span"))
    }

    pub(super) fn push(&mut self, place: Place) -> u32 {
        let index = crate::arena_index::offset(self.places.len());
        self.places.push(place);
        index
    }
}

impl Bridge<'_> {
    pub(super) fn span_callback(
        &mut self,
        method: u8,
        frame: &mut wire::Reader<'_>,
        reply: &mut wire::Writer,
    ) -> io::Result<()> {
        use wire::call::{
            BYTE_RANGE, COLUMN, DEBUG, END, FILE, JOIN, LINE, LOCAL_FILE, PARENT, RESOLVED_AT,
            SOURCE, SOURCE_TEXT, START, SUBSPAN,
        };
        let id = frame.word()?;
        let mut place = self.spans.get(id)?;
        match method {
            START | END => {
                let at = if method == START {
                    place.span.start
                } else {
                    place.span.end
                };
                place.span = Span { start: at, end: at };
                reply.word(self.spans.push(place));
            }
            DEBUG => reply.text(&format!("{:?}", place.span.start..place.span.end)),
            PARENT => reply.optional_span((place.ancestor != 0).then_some(1)),
            SOURCE => {
                place.hygiene = Hygiene::Inherited(0);
                place.ancestor = 0;
                if let Some(file) = place.file {
                    place.edition = self.graph.modules.file(file).source.edition();
                }
                reply.word(self.spans.push(place));
            }
            BYTE_RANGE => {
                reply.wide(place.span.start.into());
                reply.wide(place.span.end.into());
            }
            LINE | COLUMN => {
                let (line, column) = self.line_column(place)?;
                reply.wide(if method == LINE { line } else { column }.into());
            }
            FILE | LOCAL_FILE => {
                let requested = if let Some(file) = place.file {
                    &self
                        .graph
                        .modules
                        .file(file)
                        .expansion
                        .as_ref()
                        .ok_or(crate::source::Missing("procedural macro source file"))?
                        .requested
                } else {
                    self.definition
                };
                if method == FILE {
                    reply.text(&builtins::requested_name(requested));
                } else {
                    reply.optional_text(
                        (requested != std::path::Path::new("<stdin>"))
                            .then(|| requested.to_str())
                            .flatten(),
                    );
                }
            }
            SOURCE_TEXT => reply.optional_text(self.source_text(place)),
            JOIN => {
                let other = self.spans.get(frame.word()?)?;
                let joined = (place.file == other.file
                    && place.hygiene == other.hygiene
                    && place.edition == other.edition)
                    .then(|| {
                        place.span.start = place.span.start.min(other.span.start);
                        place.span.end = place.span.end.max(other.span.end);
                        self.spans.push(place)
                    });
                reply.optional_span(joined);
            }
            SUBSPAN => {
                let size = u64::from(place.span.end - place.span.start);
                let start = bound(frame, false, 0)?;
                let end = bound(frame, true, size)?;
                let subspan = match (start, end) {
                    (Some(start), Some(end)) if start <= end && end <= size => {
                        place.span.end = place.span.start
                            + u32::try_from(end)
                                .map_err(|_| crate::source::Missing("bounded subspan offset"))?;
                        place.span.start += u32::try_from(start)
                            .map_err(|_| crate::source::Missing("bounded subspan offset"))?;
                        self.source_text(place)
                            .is_some()
                            .then(|| self.spans.push(place))
                    }
                    _ => None,
                };
                reply.optional_span(subspan);
            }
            RESOLVED_AT => {
                let other = self.spans.get(frame.word()?)?;
                place.hygiene = other.hygiene;
                place.edition = other.edition;
                reply.word(self.spans.push(place));
            }
            _ => return Err(wire::invalid("unknown procedural macro callback")),
        }
        Ok(())
    }

    fn source_text(&self, place: Place) -> Option<&str> {
        let file = self.graph.modules.file(place.file?);
        file.source
            .text()
            .get(place.span.start as usize..place.span.end as usize)
    }

    fn line_column(&mut self, place: Place) -> io::Result<(u32, u32)> {
        let Some(file_id) = place.file else {
            return Ok((1, 1));
        };
        let file = self.graph.modules.file(file_id);
        let info = file
            .expansion
            .as_ref()
            .ok_or(crate::source::Missing("procedural macro source"))?;
        let index = self
            .lines
            .entry(info.physical_file(file_id))
            .or_insert_with(|| {
                LineIndex::new(file.source.spelling(Span {
                    start: 0,
                    end: info.physical_end,
                }))
            });
        Ok(index.at(place.span.start)?)
    }
}

fn bound(frame: &mut wire::Reader<'_>, end: bool, default: u64) -> io::Result<Option<u64>> {
    let value = match frame.byte()? {
        0 => frame.wide()?.checked_add(u64::from(end)),
        1 => frame.wide()?.checked_add(u64::from(!end)),
        2 => Some(default),
        _ => return Err(wire::invalid("invalid span bound")),
    };
    Ok(value)
}
