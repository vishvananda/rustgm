//! Procedural macros inside crate expansion: the session's procedural-macro
//! crates and their entries, the run of one bang entry in its host, and the
//! trees, text and spans exchanged with it.
mod attributes;
mod calls;
pub(super) mod entries;
mod items;
mod lexing;
mod reentry;
pub(super) mod trees;
pub(super) use calls::Request;

/// What procedural attribute and derive macros keep across a compilation.
#[derive(Default)]
pub(super) struct Items {
    pub(super) recorded: items::Recorded,
    /// Each replaced owner and the root of the items its attribute produced.
    pub(super) replaced: Vec<(super::NodeKey, super::NodeId)>,
    /// Derive helper attribute names, by the span of the item that registers them.
    pub(super) helpers: Vec<Helper>,
}
/// A derive helper attribute name, inert inside its item.
pub(super) struct Helper {
    pub(super) file: super::FileId,
    pub(super) span: crate::syntax::token_tree::Span,
    pub(super) name: Box<str>,
}
