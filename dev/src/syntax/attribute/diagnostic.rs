//! Shared syntax of a diagnostic message, label, or note option.
use crate::{
    lex::token::Punctuation,
    syntax::token_tree::{Forest, TreeRange},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OptionKind {
    Message,
    Label,
    Note,
}

pub(crate) fn option(forest: &Forest, source: &str, range: TreeRange) -> Option<(OptionKind, u32)> {
    let kind = match forest.name(source, range.start)? {
        "message" => OptionKind::Message,
        "label" => OptionKind::Label,
        "note" => OptionKind::Note,
        _ => return None,
    };
    (range.end == range.start + 3 && forest.punctuation(range.start + 1, Punctuation::Equal))
        .then_some((kind, range.start + 2))
}
