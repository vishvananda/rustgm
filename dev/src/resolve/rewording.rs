//! Read a diagnostic directive on its actual configured declaration, on failure.
use super::{package::Package, unit::NodeKey};
use crate::{
    lex::token::Punctuation,
    literal::{self, Value},
    syntax::{
        ast::Kind,
        attribute::{
            Attribute, Input,
            diagnostic::{OptionKind, option},
        },
        token_tree::{Forest, TreeRange},
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Diagnostic {
    Const,
    UnmatchedArgs,
    Move,
}

impl Diagnostic {
    pub(crate) fn from_path(attribute: Attribute, forest: &Forest, source: &str) -> Option<Self> {
        let path = attribute.path;
        if path.end != path.start + 3
            || forest.name(source, path.start) != Some("diagnostic")
            || !forest.punctuation(path.start + 1, Punctuation::ColonColon)
        {
            return None;
        }
        Some(match forest.name(source, path.start + 2)? {
            "on_const" => Self::Const,
            "on_unmatched_args" => Self::UnmatchedArgs,
            "on_move" => Self::Move,
            _ => return None,
        })
    }

    #[cold]
    pub(crate) fn render(
        self,
        package: &Package,
        key: NodeKey,
        fallback: &str,
        mut argument: impl FnMut(&str) -> Option<String>,
    ) -> Result<Option<String>, super::package::Error> {
        let unit = package.unit(key.file);
        let source = unit.source.text();
        let mut rows = unit
            .configured
            .owners
            .iter()
            .filter(|owner| {
                owner.enabled
                    && matches!(
                        unit.configured.ast.node(owner.node).kind,
                        Kind::Attributed { value, .. } if value == key.node
                    )
            })
            .flat_map(|owner| unit.retained_attributes(owner.attributes.clone()))
            .filter_map(|(attribute, forest)| {
                let Input::Delimited(group) = attribute.input else {
                    return None;
                };
                (!attribute.unsafe_wrapper
                    && Self::from_path(attribute, forest, source) == Some(self))
                .then(|| forest.children(group).map(|range| (forest, range)))
                .flatten()
            })
            .peekable();
        if rows.peek().is_none() || !package.requested_diagnostic(key.file, self)? {
            return Ok(None);
        }
        let mut directive = Directive::default();
        for (forest, range) in rows {
            directive.read(forest, source, range, &mut argument);
        }
        Ok(directive.compose(fallback))
    }
}

#[derive(Default)]
struct Directive {
    message: Option<String>,
    label: Option<String>,
    notes: Vec<String>,
    bytes: usize,
}

impl Directive {
    fn read(
        &mut self,
        forest: &Forest,
        source: &str,
        range: TreeRange,
        argument: &mut impl FnMut(&str) -> Option<String>,
    ) {
        let mut start = range.start;
        while start < range.end {
            let Some(limit) = (64 * 1024 * 1024_usize).checked_sub(self.bytes + 64) else {
                return;
            };
            let mut end = start;
            while end < range.end && !forest.punctuation(end, Punctuation::Comma) {
                end = forest.after(end);
            }
            let entry = option(forest, source, TreeRange { start, end });
            if let Some((kind, value)) = entry
                && let Some(token) = forest.token(value)
                && let Ok(Some(Value::String(value))) = literal::interpret(source, token)
                && let Ok(value) = std::str::from_utf8(&value)
                && let Some(text) = format_template(value, argument, limit)
            {
                self.bytes = self.bytes.saturating_add(text.len() + 64);
                match kind {
                    OptionKind::Message if self.message.is_none() => self.message = Some(text),
                    OptionKind::Label if self.label.is_none() => self.label = Some(text),
                    OptionKind::Note => self.notes.push(text),
                    _ => {}
                }
            }
            start = end.saturating_add(1);
        }
    }

    fn compose(self, fallback: &str) -> Option<String> {
        if self.message.is_none() && self.label.is_none() && self.notes.is_empty() {
            return None;
        }
        let mut message = self.message.unwrap_or_else(|| fallback.to_owned());
        if let Some(label) = self.label {
            message.push_str("\nlabel: ");
            message.push_str(&label);
        }
        for note in self.notes {
            message.push_str("\nnote: ");
            message.push_str(&note);
        }
        Some(message)
    }
}

fn format_template(
    mut template: &str,
    argument: &mut impl FnMut(&str) -> Option<String>,
    limit: usize,
) -> Option<String> {
    let mut text = String::with_capacity(template.len().min(limit));
    while let Some(index) = template.find(['{', '}']) {
        append(&mut text, &template[..index], limit)?;
        let brace = char::from(template.as_bytes()[index]);
        template = &template[index + 1..];
        if let Some(rest) = template.strip_prefix(brace) {
            append(&mut text, &template[..1], limit)?;
            template = rest;
        } else if brace == '{' {
            let (name, rest) = template.split_once('}')?;
            if let Some(value) = argument(name) {
                append(&mut text, &value, limit)?;
            } else {
                append(&mut text, "{", limit)?;
                append(&mut text, &template[..=name.len()], limit)?;
            }
            template = rest;
        } else {
            return None;
        }
    }
    append(&mut text, template, limit)?;
    Some(text)
}

fn append(text: &mut String, part: &str, limit: usize) -> Option<()> {
    if part.len() > limit.saturating_sub(text.len()) {
        return None;
    }
    text.push_str(part);
    Some(())
}
