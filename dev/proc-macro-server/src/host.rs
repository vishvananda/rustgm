//! The bridge's `Server`, as `rustc_expand/src/proc_macro_server.rs` is
//! rustc's: tree work happens here, and everything that needs the
//! compilation's source, lexer, printer or span table is a callback.
use std::io;
use std::ops::{Bound, Range};
use std::os::unix::net::UnixStream;

use proc_macro::Level;
use proc_macro::bridge::server::Server;
use proc_macro::bridge::{Diagnostic, ExpnGlobals, Literal};

use crate::wire::{Reader, Span, Stream, Symbol, Tree, Writer, notify, tag};

/// Callback methods, in the order of the compilation's dispatcher.
mod call {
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

/// One expansion's server: the connection, the request's spans and the
/// spans the macro saved.
pub struct Host<'a> {
    connection: &'a UnixStream,
    globals: ExpnGlobals<Span>,
    saved: Vec<Span>,
    /// The first transport failure. Bridge methods cannot fail, so later
    /// calls answer with neutral values and the caller reports this error
    /// once the entry returns.
    failure: Option<io::Error>,
}
impl<'a> Host<'a> {
    pub fn new(connection: &'a UnixStream, globals: ExpnGlobals<Span>) -> Self {
        Self {
            connection,
            globals,
            saved: Vec::new(),
            failure: None,
        }
    }
    pub fn take_failure(&mut self) -> Option<io::Error> {
        self.failure.take()
    }
    /// Send one frame, keeping the first failure.
    fn send(&mut self, frame: io::Result<Writer>) {
        if self.failure.is_some() {
            return;
        }
        let mut connection = self.connection;
        if let Err(error) = frame.and_then(|frame| frame.send(&mut connection)) {
            self.failure = Some(error);
        }
    }
    /// Make one callback and decode its reply, or `None` after a failure.
    fn call<T>(
        &mut self,
        write: impl FnOnce(&mut Writer) -> io::Result<()>,
        read: impl FnOnce(&mut Reader) -> io::Result<T>,
    ) -> Option<T> {
        if self.failure.is_some() {
            return None;
        }
        let mut connection = self.connection;
        let mut frame = Writer::new(tag::CALL);
        let answer = write(&mut frame)
            .and_then(|()| frame.send(&mut connection))
            .and_then(|()| Reader::receive(&mut connection))
            .and_then(|(tag, mut reply)| {
                if tag != tag::REPLY {
                    return Err(crate::wire::invalid(
                        "callback answered by a non-reply frame",
                    ));
                }
                let value = read(&mut reply)?;
                reply.end()?;
                Ok(value)
            });
        match answer {
            Ok(value) => Some(value),
            Err(error) => {
                self.failure = Some(error);
                None
            }
        }
    }
    fn span_call<T>(
        &mut self,
        method: u8,
        span: Span,
        read: impl FnOnce(&mut Reader) -> io::Result<T>,
    ) -> Option<T> {
        self.call(
            |frame| {
                frame.byte(method);
                frame.span(span);
                Ok(())
            },
            read,
        )
    }
    fn text_call<T>(
        &mut self,
        method: u8,
        text: &str,
        read: impl FnOnce(&mut Reader) -> io::Result<T>,
    ) -> Option<T> {
        self.call(
            |frame| {
                frame.byte(method);
                frame.text(text)
            },
            read,
        )
    }
}

/// `Ok(value)` or `Err(message)`, as a status byte and the value.
fn result<T>(
    reply: &mut Reader,
    ok: impl FnOnce(&mut Reader) -> io::Result<T>,
) -> io::Result<Result<T, String>> {
    if reply.flag()? {
        reply.text().map(Err)
    } else {
        ok(reply).map(Ok)
    }
}

fn level(level: Level) -> u8 {
    match level {
        Level::Error => 0,
        Level::Warning => 1,
        Level::Note => 2,
        _ => 3,
    }
}

fn diagnostic(frame: &mut Writer, diagnostic: &Diagnostic<Span>) -> io::Result<()> {
    frame.byte(level(diagnostic.level));
    frame.text(&diagnostic.message)?;
    frame.word(
        u32::try_from(diagnostic.spans.len())
            .map_err(|_| crate::wire::invalid("too many spans"))?,
    );
    for &span in &diagnostic.spans {
        frame.span(span);
    }
    frame.word(
        u32::try_from(diagnostic.children.len())
            .map_err(|_| crate::wire::invalid("too many notes"))?,
    );
    for child in &diagnostic.children {
        self::diagnostic(frame, child)?;
    }
    Ok(())
}

fn bound(frame: &mut Writer, bound: Bound<usize>) -> io::Result<()> {
    match bound {
        Bound::Included(value) => {
            frame.byte(0);
            frame.size(value)
        }
        Bound::Excluded(value) => {
            frame.byte(1);
            frame.size(value)
        }
        Bound::Unbounded => {
            frame.byte(2);
            Ok(())
        }
    }
}

fn concat(base: Option<Stream>, trees: impl IntoIterator<Item = Tree>) -> Stream {
    let mut stream = base.unwrap_or_default();
    stream.0.extend(trees);
    stream
}

impl Server for &mut Host<'_> {
    type TokenStream = Stream;
    type Span = Span;
    type Symbol = Symbol;

    fn globals(&mut self) -> ExpnGlobals<Span> {
        let ExpnGlobals {
            def_site,
            call_site,
            mixed_site,
        } = self.globals;
        ExpnGlobals {
            def_site,
            call_site,
            mixed_site,
        }
    }
    fn intern_symbol(ident: &str) -> Symbol {
        Symbol(ident.to_owned())
    }
    fn with_symbol_string(symbol: &Symbol, f: impl FnOnce(&str)) {
        f(&symbol.0);
    }
    fn injected_env_var(&mut self, _var: &str) -> Option<String> {
        // RustGM injects no logical environment.
        None
    }
    fn track_env_var(&mut self, var: &str, value: Option<&str>) {
        let mut frame = Writer::new(tag::NOTIFY);
        frame.byte(notify::ENVIRONMENT);
        let written = frame.text(var).and_then(|()| frame.optional_text(value));
        self.send(written.map(|()| frame));
    }
    fn track_path(&mut self, path: &str) {
        let mut frame = Writer::new(tag::NOTIFY);
        frame.byte(notify::PATH);
        let written = frame.text(path);
        self.send(written.map(|()| frame));
    }
    fn literal_from_str(&mut self, s: &str) -> Result<Literal<Span, Symbol>, String> {
        self.text_call(call::LITERAL_FROM_STR, s, |reply| {
            result(reply, Reader::literal)
        })
        .unwrap_or_else(|| Err("the compilation did not answer".to_owned()))
    }
    fn emit_diagnostic(&mut self, value: Diagnostic<Span>) {
        let mut frame = Writer::new(tag::NOTIFY);
        frame.byte(notify::DIAGNOSTIC);
        let written = diagnostic(&mut frame, &value);
        self.send(written.map(|()| frame));
    }
    fn ts_drop(&mut self, _stream: Stream) {}
    fn ts_clone(&mut self, stream: &Stream) -> Stream {
        stream.clone()
    }
    fn ts_is_empty(&mut self, stream: &Stream) -> bool {
        stream.0.is_empty()
    }
    fn ts_expand_expr(&mut self, _stream: &Stream) -> Result<Stream, ()> {
        // `TokenStream::expand_expr` is unstable; rustc refuses most inputs too.
        Err(())
    }
    fn ts_from_str(&mut self, src: &str) -> Result<Stream, String> {
        self.text_call(call::FROM_STR, src, |reply| result(reply, Reader::stream))
            .unwrap_or_else(|| Err("the compilation did not answer".to_owned()))
    }
    fn ts_to_string(&mut self, stream: &Stream) -> String {
        self.call(
            |frame| {
                frame.byte(call::TO_STRING);
                frame.stream(stream)
            },
            Reader::text,
        )
        .unwrap_or_default()
    }
    fn ts_from_token_tree(&mut self, tree: Tree) -> Stream {
        Stream(vec![tree])
    }
    fn ts_concat_trees(&mut self, base: Option<Stream>, trees: Vec<Tree>) -> Stream {
        concat(base, trees)
    }
    fn ts_concat_streams(&mut self, base: Option<Stream>, streams: Vec<Stream>) -> Stream {
        concat(base, streams.into_iter().flat_map(|stream| stream.0))
    }
    fn ts_into_trees(&mut self, stream: Stream) -> Vec<Tree> {
        stream.0
    }
    fn span_debug(&mut self, span: Span) -> String {
        self.span_call(call::DEBUG, span, Reader::text)
            .unwrap_or_default()
    }
    fn span_parent(&mut self, span: Span) -> Option<Span> {
        self.span_call(call::PARENT, span, Reader::optional_span)
            .flatten()
    }
    fn span_source(&mut self, span: Span) -> Span {
        self.span_call(call::SOURCE, span, Reader::span)
            .unwrap_or(span)
    }
    fn span_byte_range(&mut self, span: Span) -> Range<usize> {
        self.span_call(call::BYTE_RANGE, span, |reply| {
            Ok(reply.size()?..reply.size()?)
        })
        .unwrap_or(0..0)
    }
    fn span_start(&mut self, span: Span) -> Span {
        self.span_call(call::START, span, Reader::span)
            .unwrap_or(span)
    }
    fn span_end(&mut self, span: Span) -> Span {
        self.span_call(call::END, span, Reader::span)
            .unwrap_or(span)
    }
    fn span_line(&mut self, span: Span) -> usize {
        self.span_call(call::LINE, span, Reader::size).unwrap_or(1)
    }
    fn span_column(&mut self, span: Span) -> usize {
        self.span_call(call::COLUMN, span, Reader::size)
            .unwrap_or(1)
    }
    fn span_file(&mut self, span: Span) -> String {
        self.span_call(call::FILE, span, Reader::text)
            .unwrap_or_default()
    }
    fn span_local_file(&mut self, span: Span) -> Option<String> {
        self.span_call(call::LOCAL_FILE, span, Reader::optional_text)
            .flatten()
    }
    fn span_join(&mut self, span: Span, other: Span) -> Option<Span> {
        self.call(
            |frame| {
                frame.byte(call::JOIN);
                frame.span(span);
                frame.span(other);
                Ok(())
            },
            Reader::optional_span,
        )
        .flatten()
    }
    fn span_subspan(&mut self, span: Span, start: Bound<usize>, end: Bound<usize>) -> Option<Span> {
        self.call(
            |frame| {
                frame.byte(call::SUBSPAN);
                frame.span(span);
                bound(frame, start)?;
                bound(frame, end)
            },
            Reader::optional_span,
        )
        .flatten()
    }
    fn span_resolved_at(&mut self, span: Span, at: Span) -> Span {
        self.call(
            |frame| {
                frame.byte(call::RESOLVED_AT);
                frame.span(span);
                frame.span(at);
                Ok(())
            },
            Reader::span,
        )
        .unwrap_or(span)
    }
    fn span_source_text(&mut self, span: Span) -> Option<String> {
        self.span_call(call::SOURCE_TEXT, span, Reader::optional_text)
            .flatten()
    }
    fn span_save_span(&mut self, span: Span) -> usize {
        self.saved.push(span);
        self.saved.len() - 1
    }
    fn span_recover_proc_macro_span(&mut self, id: usize) -> Span {
        self.saved
            .get(id)
            .copied()
            .unwrap_or(self.globals.call_site)
    }
    fn symbol_normalize_and_validate_ident(&mut self, string: &str) -> Result<Symbol, ()> {
        self.text_call(call::IDENT, string, |reply| {
            if reply.flag()? {
                Ok(None)
            } else {
                reply.text().map(Some)
            }
        })
        .flatten()
        .map(Symbol)
        .ok_or(())
    }
}
