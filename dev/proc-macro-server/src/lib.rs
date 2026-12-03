//! The `proc_macro` bridge's server half for procedural-macro hosts built by
//! `RustGM`.
//!
//! rustc runs a macro crate inside its own process, and
//! `rustc_expand/src/proc_macro_server.rs` answers the bridge. `RustGM` cannot
//! load code into itself, so each macro crate becomes a host executable: the
//! original `proc_macro` library, the macro crate and this crate, compiled by
//! `RustGM` in one session. The generated entry point calls [`serve`] with the
//! table that rustc's harness would generate.
//!
//! The host connects to the Unix-domain socket named by its only argument,
//! greets the compilation and then runs one entry per request until the
//! compilation shuts it down. The protocol is in [`wire`].
#![feature(proc_macro_internals, proc_macro_diagnostic)]
#![expect(
    internal_features,
    reason = "the bridge's server API is internal to proc_macro"
)]

extern crate proc_macro;

mod host;
/// The protocol's constants, shared with the compilation's codec.
#[path = "../../src/expand/procedural/protocol.rs"]
mod protocol;
mod wire;

use std::io;
use std::os::unix::net::UnixStream;
use std::process::ExitCode;

use proc_macro::bridge::ExpnGlobals;
use proc_macro::bridge::client::Client;
use proc_macro::bridge::server::SAME_THREAD;

use wire::{Reader, Writer, invalid, kind, tag};

/// Serve the generated table until the compilation shuts the host down.
#[must_use]
pub fn serve(table: &'static [Client], identity: &str) -> ExitCode {
    match run(table, identity) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rustgm procedural-macro host: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(table: &[Client], identity: &str) -> io::Result<()> {
    let mut arguments = std::env::args_os().skip(1);
    let (Some(socket), None) = (arguments.next(), arguments.next()) else {
        return Err(invalid(
            "the host takes one argument: the compilation's socket",
        ));
    };
    let connection = UnixStream::connect(socket)?;
    install_hook(connection.try_clone()?);
    let mut hello = Writer::new(tag::HELLO);
    hello.word(wire::VERSION);
    hello.text(identity)?;
    hello.word(u32::try_from(table.len()).map_err(|_| invalid("too many entries"))?);
    hello.send(&mut &connection)?;
    loop {
        let (tag, mut request) = Reader::receive(&mut &connection)?;
        match tag {
            tag::EXPAND => expand(table, &connection, &mut request)?,
            tag::SHUTDOWN => return request.end(),
            _ => return Err(invalid("unexpected request")),
        }
    }
}

/// Run one entry and send its result.
fn expand(table: &[Client], connection: &UnixStream, request: &mut Reader) -> io::Result<()> {
    let entry = usize::try_from(request.word()?).map_err(|_| invalid("entry index overflows"))?;
    let kind = request.byte()?;
    let globals = ExpnGlobals {
        def_site: request.span()?,
        call_site: request.span()?,
        mixed_site: request.span()?,
    };
    let input = request.stream()?;
    let attribute = if kind == kind::ATTRIBUTE {
        Some(request.stream()?)
    } else {
        None
    };
    request.end()?;
    let client = table
        .get(entry)
        .ok_or_else(|| invalid("entry index is outside the table"))?;
    let mut host = host::Host::new(connection, globals);
    // `force_show_panics` makes the client's hook always defer to ours, which
    // under the abort profile is the only way a panic message leaves.
    let output = match attribute {
        Some(attribute) => client.run2(&SAME_THREAD, &mut host, attribute, input, true),
        None if kind == kind::BANG || kind == kind::DERIVE => {
            client.run1(&SAME_THREAD, &mut host, input, true)
        }
        None => return Err(invalid("unknown entry kind")),
    };
    if let Some(error) = host.take_failure() {
        return Err(error);
    }
    let mut frame = Writer::new(tag::RESULT);
    match output {
        Ok(stream) => {
            frame.flag(false);
            frame.stream(&stream)?;
        }
        Err(message) => {
            // Reached only once panics unwind (PA40); under abort the hook
            // reports the panic and the process ends inside the entry.
            frame.flag(true);
            frame.optional_text(message.as_str())?;
        }
    }
    frame.send(&mut &*connection)
}

/// Report a panic's message to the compilation before the runtime aborts.
fn install_hook(connection: UnixStream) {
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied());
        let mut frame = Writer::new(tag::PANIC);
        if frame.optional_text(message).is_ok() {
            // The process is ending; a failed report leaves the compilation
            // with the abort itself.
            let _ = frame.send(&mut &connection);
        }
    }));
}
