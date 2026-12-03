//! Procedural macros inside crate expansion: the session's procedural-macro
//! crates and their entries, the run of one bang entry in its host, and the
//! trees, text and spans exchanged with it.
mod calls;
pub(super) mod entries;
mod lexing;
mod reentry;
pub(super) mod trees;
