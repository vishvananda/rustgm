//! Procedural macro tokens and callbacks. The driver supplies the host
//! implementation and owns all process, timeout and filesystem operations.
mod codec;
mod print;
#[path = "expand/procedural/protocol.rs"]
pub(crate) mod protocol;
mod tokens;

use crate::source::Span;
pub(crate) use codec::{Delimiter, Group, Literal, Node, Reader, Tree, Writer, invalid};
pub(crate) use print::print;
pub(crate) use protocol::{MAX_DEPTH, call, spacing};
use std::{io, path::Path};
pub(crate) use tokens::{TokenReader, read_tokens};

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
#[repr(u8)]
pub(crate) enum Kind {
    Bang = protocol::kind::BANG,
    Attribute = protocol::kind::ATTRIBUTE,
    Derive = protocol::kind::DERIVE,
}

impl Kind {
    pub(crate) fn attribute(name: &str) -> Option<Self> {
        match name {
            "proc_macro" => Some(Self::Bang),
            "proc_macro_attribute" => Some(Self::Attribute),
            "proc_macro_derive" => Some(Self::Derive),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct EntryKey(pub(crate) u32, pub(crate) u32);

pub(crate) trait Callbacks {
    fn callback(
        &mut self,
        method: u8,
        frame: &mut Reader<'_>,
        reply: &mut Writer,
        errors: &mut Vec<String>,
    ) -> io::Result<()>;
}

pub(crate) trait Hosts {
    fn has_item_macros(&self) -> bool;
    fn contains(&self, name: &str) -> bool;
    fn crate_names(&self) -> Vec<&str>;
    fn exports(&self, name: &str) -> Option<Vec<(&str, Kind, EntryKey)>>;
    fn entry(&self, krate: &str, name: &str, kind: Kind) -> Option<EntryKey>;
    /// The build identity of the host selected as `krate`.
    fn identity(&self, krate: &str) -> Option<&str>;
    /// An entry of any loaded host, including one loaded only because a
    /// dependency re-exports its macros.
    fn identity_entry(&self, identity: &str, name: &str, kind: Kind) -> Option<EntryKey>;
    fn definition(&self, key: EntryKey) -> (&Path, Span, crate::edition::Edition);
    fn helpers(&self, key: EntryKey) -> &[Box<str>];
    fn expand(
        &mut self,
        entry: EntryKey,
        spans: [u32; 3],
        input: &[Tree],
        attribute: Option<&[Tree]>,
        callbacks: &mut dyn Callbacks,
    ) -> Result<Vec<Tree>, String>;
}
