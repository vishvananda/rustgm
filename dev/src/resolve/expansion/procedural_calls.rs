//! Procedural bang macros: the session's procedural-macro crates, the run of
//! one entry in its host, and the host's callbacks.
//!
//! The host speaks only the protocol in `expand::procedural::codec`. The
//! compilation answers every callback from its own lexer and span table, so a
//! macro never sees compiler state beyond the spans it was given.
use super::{
    Body, Definition, Engine, Error, ExpansionId, FileId, Location, ModuleId, Scope, Sources,
    SyntaxContextId, Transparency, Visit,
    procedural_trees::{self, SpanRow},
};
use crate::{
    expand::{
        builtin::BuiltinKind,
        macros::input::Input,
        procedural::{
            EntryKind,
            codec::{self, Bound, Reader, Tree, Writer, call, notify, tag},
            literals,
        },
        stream::Stream,
    },
    lex::{Lexer, token::Kind},
    syntax::token_tree::Span,
};

/// The most callbacks one expansion may make.
const MAX_CALLBACKS: usize = 1 << 20;

impl<S: Sources> Engine<'_, S> {
    /// Bind each procedural-macro crate the session names, and make one
    /// definition per entry.
    pub(super) fn import_procedural(&mut self) -> Result<(), Error> {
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
    pub(super) fn run_procedural(
        &mut self,
        visit: Visit,
        file: FileId,
        definition: usize,
        context: ExpansionId,
        input: &Input,
    ) -> Result<Stream, Error> {
        let Body::Procedural { krate, entry, .. } = self.definitions[definition].body else {
            return Err(Error::at(file, 0, "definition is not procedural"));
        };
        let package = &self.loader.package;
        let original = package.unit(file).configured.ast.node(visit.node).span;
        let at = |message: &str| Error::at(file, original.start, message);
        let call_site = super::super::unit::contexts::callee(&package.units, file, visit.node)?;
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
                })
                .map_err(at)?;
        }
        let trees = procedural_trees::input(
            &self.loader.package,
            &self.captures,
            &mut self.procedural_spans,
            file,
            &input.tokens,
            0,
        )?;
        let mut frame = Writer::new(tag::EXPAND);
        frame.word(u32::try_from(entry).map_err(|_| at("entry index overflows"))?);
        frame.byte(codec::kind::BANG);
        for span in globals {
            frame.word(span);
        }
        frame.stream(&trees).map_err(at)?;
        let frame = frame.finish().map_err(at)?;
        self.send(krate, &frame).map_err(|message| at(&message))?;
        let output = self.exchange(krate, globals[1], file, original)?;
        procedural_trees::output(&output, &self.procedural_spans, context).map_err(at)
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
    ) -> Result<Vec<Tree>, Error> {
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
                    if let Some(error) = errors.first() {
                        return Err(self.diagnostic_error(error, file, original));
                    }
                    return output.map_err(|message| panicked(file, original, message.as_deref()));
                }
                tag::PANIC => {
                    let message = reader.optional_text().map_err(failed)?;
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
            call::FROM_STR | call::LITERAL_FROM_STR | call::IDENT => {
                let text = request.text()?;
                match lex_callback(method, &text, call_site) {
                    Ok(trees) => {
                        reply.flag(false);
                        match (method, trees.as_slice()) {
                            (call::FROM_STR, _) => reply.stream(&trees)?,
                            (call::LITERAL_FROM_STR, [Tree::Literal(literal)]) => {
                                reply.literal(literal)?;
                            }
                            (call::IDENT, [Tree::Ident { symbol, .. }]) => reply.text(symbol)?,
                            _ => return Err("callback produced the wrong tree"),
                        }
                    }
                    Err(message) => {
                        reply.flag(true);
                        if method != call::IDENT {
                            reply.text(message)?;
                        }
                    }
                }
            }
            call::TO_STRING => {
                let trees = request.stream()?;
                reply.text(&print(&trees))?;
            }
            call::JOIN | call::RESOLVED_AT => {
                let (first, second) = (request.word()?, request.word()?);
                if method == call::JOIN {
                    let joined = procedural_trees::join(&mut self.procedural_spans, first, second)?;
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

/// Trees for `from_str`, `literal_from_str` and ident validation; every
/// tree takes the call site's span, as rustc gives them.
fn lex_callback(method: u8, text: &str, call_site: u32) -> Result<Vec<Tree>, &'static str> {
    let mut trees = lex(text, call_site)?;
    match method {
        call::LITERAL_FROM_STR => {
            if let [Tree::Punct { ch: b'-', .. }, Tree::Literal(literal)] = trees.as_mut_slice()
                && matches!(
                    literal.kind,
                    codec::LiteralKind::Integer | codec::LiteralKind::Float
                )
            {
                literal.symbol.insert(0, '-');
                trees.remove(0);
            }
            if matches!(trees.as_slice(), [Tree::Literal(_)]) {
                Ok(trees)
            } else {
                Err("cannot parse string into literal")
            }
        }
        call::IDENT if matches!(trees.as_slice(), [Tree::Ident { raw: false, .. }]) => Ok(trees),
        call::IDENT => Err("invalid identifier"),
        _ => Ok(trees),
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

/// The physical source location a span stands for, through expansion origins.
fn physical(package: &super::Package, mut location: Location) -> Option<Location> {
    for _ in 0..64 {
        if (location.span.start as usize) < package.unit(location.file).source.physical_len() {
            return Some(location);
        }
        let origin = package.origin(location.file, location.span.start)?;
        location = origin.original;
    }
    None
}

/// Lex a string into bridge trees, every one at `span`.
fn lex(text: &str, span: u32) -> Result<Vec<Tree>, &'static str> {
    let mut lexer = Lexer::new(text).map_err(|e| e.message)?;
    let mut stack: Vec<(codec::Delimiter, Vec<Tree>)> = Vec::new();
    let mut trees = Vec::new();
    let mut tokens = Vec::new();
    while let Some(token) = lexer.next_token().map_err(|e| e.message)? {
        tokens.push(token);
    }
    for (index, token) in tokens.iter().enumerate() {
        let spelling = &text[token.start as usize..token.end as usize];
        let out = stack.last_mut().map_or(&mut trees, |(_, trees)| trees);
        match token.kind {
            Kind::Whitespace | Kind::LineComment | Kind::BlockComment => {}
            Kind::OuterLineDoc | Kind::InnerLineDoc | Kind::OuterBlockDoc | Kind::InnerBlockDoc => {
                return Err("doc comments in `from_str` are not implemented");
            }
            Kind::Punctuation(punctuation) => {
                use crate::lex::token::Punctuation as P;
                let delimiter = match punctuation {
                    P::OpenParen | P::CloseParen => Some(codec::Delimiter::Parenthesis),
                    P::OpenBrace | P::CloseBrace => Some(codec::Delimiter::Brace),
                    P::OpenBracket | P::CloseBracket => Some(codec::Delimiter::Bracket),
                    _ => None,
                };
                match (delimiter, punctuation) {
                    (Some(delimiter), P::OpenParen | P::OpenBrace | P::OpenBracket) => {
                        stack.push((delimiter, Vec::new()));
                    }
                    (Some(delimiter), _) => {
                        let (open, stream) = stack.pop().ok_or("unbalanced delimiter")?;
                        if open != delimiter {
                            return Err("mismatched delimiter");
                        }
                        stack
                            .last_mut()
                            .map_or(&mut trees, |(_, trees)| trees)
                            .push(Tree::Group(codec::Group {
                                delimiter,
                                open: span,
                                close: span,
                                entire: span,
                                stream,
                            }));
                    }
                    (None, _) => {
                        let next_punct = tokens.get(index + 1).is_some_and(|next| {
                            next.start == token.end && matches!(next.kind, Kind::Punctuation(_))
                        });
                        let count = spelling.len();
                        for (position, ch) in spelling.bytes().enumerate() {
                            out.push(Tree::Punct {
                                ch,
                                joint: position + 1 < count || next_punct,
                                span,
                            });
                        }
                    }
                }
            }
            Kind::Identifier | Kind::RawIdentifier => out.push(Tree::Ident {
                symbol: spelling.trim_start_matches("r#").to_owned(),
                raw: token.kind == Kind::RawIdentifier,
                span,
            }),
            Kind::Lifetime | Kind::RawLifetime => {
                let name = &spelling[1..];
                out.push(Tree::Punct {
                    ch: b'\'',
                    joint: true,
                    span,
                });
                out.push(Tree::Ident {
                    symbol: name.trim_start_matches("r#").to_owned(),
                    raw: name.starts_with("r#"),
                    span,
                });
            }
            kind => {
                let (kind, symbol, suffix) =
                    literals::parts(kind, spelling).ok_or("token has no bridge form")?;
                out.push(Tree::Literal(codec::Literal {
                    kind,
                    symbol: symbol.to_owned(),
                    suffix: suffix.map(str::to_owned),
                    span,
                }));
            }
        }
    }
    if stack.is_empty() {
        Ok(trees)
    } else {
        Err("unclosed delimiter")
    }
}

/// Trees as source text: one space between tokens, none after joint
/// punctuation.
fn print(trees: &[Tree]) -> String {
    let mut text = String::new();
    print_into(trees, &mut text);
    text
}

fn print_into(trees: &[Tree], text: &mut String) {
    let mut space = false;
    for tree in trees {
        if space {
            text.push(' ');
        }
        space = true;
        match tree {
            Tree::Group(group) => {
                let (open, close) = match group.delimiter {
                    codec::Delimiter::Parenthesis => ("(", ")"),
                    codec::Delimiter::Brace => ("{ ", " }"),
                    codec::Delimiter::Bracket => ("[", "]"),
                    codec::Delimiter::None => ("", ""),
                };
                text.push_str(open);
                print_into(&group.stream, text);
                text.push_str(close);
            }
            Tree::Punct { ch, joint, .. } => {
                text.push(char::from(*ch));
                space = !joint;
            }
            Tree::Ident { symbol, raw, .. } => {
                if *raw {
                    text.push_str("r#");
                }
                text.push_str(symbol);
            }
            Tree::Literal(literal) => text.push_str(&literals::spelling(literal)),
        }
    }
}
