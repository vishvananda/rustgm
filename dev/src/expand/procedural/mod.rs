//! Procedural-macro crates as `RustGM` builds and uses them: the interface that
//! a host build writes and a target compilation reads, and the harness crate
//! that turns a macro crate into a host executable.
//!
//! The interface is the only record of a host's entries: rustc keeps their
//! names in private metadata, and the table itself carries none.
pub mod codec;
pub mod harness;
pub mod interface;
pub mod literals;
pub mod protocol;

use crate::support::edition::Edition;

/// What an entry's attribute declares it to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// `#[proc_macro]`: invoked as `name!(...)`.
    Bang,
    /// `#[proc_macro_attribute]`: applied as `#[name(...)]`.
    Attribute,
    /// `#[proc_macro_derive(Trait, attributes(helpers...))]`.
    Derive { helpers: Vec<String> },
}
impl EntryKind {
    /// The bridge client constructor the harness calls.
    #[must_use]
    pub const fn constructor(&self) -> &'static str {
        match self {
            Self::Attribute => "expand2",
            Self::Bang | Self::Derive { .. } => "expand1",
        }
    }
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Self::Bang => "bang",
            Self::Attribute => "attribute",
            Self::Derive { .. } => "derive",
        }
    }
}

/// Where an entry's function is declared, for def-site spans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: String,
    pub line: u32,
    pub column: u32,
}

/// One entry of a host's table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: EntryKind,
    /// The name the macro is used by: the function's for bang and attribute
    /// entries, the derived trait's for derives.
    pub name: String,
    /// The function's identifier as written, `r#` included.
    pub function: String,
    pub location: Location,
}

/// A procedural-macro crate's interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub crate_name: String,
    pub edition: Edition,
    /// The host build's identity key, which the host repeats when it greets.
    pub identity: String,
    pub entries: Vec<Entry>,
}

/// An identity key is printable and has no separator.
#[must_use]
pub fn valid_identity(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 256
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// A procedural-macro crate as a target compilation names it.
#[derive(Clone, Debug)]
pub struct Extern {
    /// The name the target uses, as `--extern` gives it.
    pub alias: String,
    pub interface: Interface,
}

/// The driver's connection to the hosts of the session's procedural-macro
/// crates, indexed as the session lists them. The driver starts a host on
/// first use and moves whole frames, which [`codec`] encodes.
pub trait Transport {
    /// Send one frame to crate `krate`'s host.
    ///
    /// # Errors
    /// Reports a host that cannot start or no longer accepts frames.
    fn send(&mut self, krate: usize, frame: &[u8]) -> Result<(), String>;
    /// The next payload from crate `krate`'s host, its tag byte first.
    ///
    /// # Errors
    /// Reports a host that exits, times out or sends a malformed frame.
    fn receive(&mut self, krate: usize) -> Result<Vec<u8>, String>;
}
