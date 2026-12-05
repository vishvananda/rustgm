//! A failed declarative matcher uses the actual macro's diagnostic attribute.
use super::{Definition, Error, FileId, Package};
use crate::{
    expand::macros::matcher::UNMATCHED_RULES,
    lex::token::{LexError, Punctuation},
    literal::{self, Value},
    syntax::{
        ast::Kind,
        attribute::{
            Input,
            diagnostic::{OptionKind, option},
        },
        token_tree::{Forest, TreeRange},
    },
};

#[cold]
pub(super) fn diagnostic(
    package: &Package,
    definition: &Definition,
    file: FileId,
    failure: LexError,
) -> Error {
    let mut error = Error::at(file, failure.offset, failure.message);
    let Some(key) = definition
        .node
        .filter(|_| failure.message == UNMATCHED_RULES)
    else {
        return error;
    };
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
            let path = attribute.path;
            let Input::Delimited(group) = attribute.input else {
                return None;
            };
            if attribute.unsafe_wrapper
                || path.end != path.start + 3
                || forest.name(source, path.start) != Some("diagnostic")
                || !forest.punctuation(path.start + 1, Punctuation::ColonColon)
                || forest.name(source, path.start + 2) != Some("on_unmatched_args")
            {
                return None;
            }
            Some((forest, forest.children(group)?))
        })
        .peekable();
    if rows.peek().is_none() {
        return error;
    }
    match package.requested_unmatched_diagnostic(key.file) {
        Ok(true) => {}
        Ok(false) => return error,
        Err(failure) => return failure,
    }
    let mut directive = Directive::default();
    let name = package.names.get(definition.name);
    for (forest, range) in rows {
        directive.read(forest, source, range, name);
    }
    if let Some(message) = directive.message {
        error.message = message;
    }
    if let Some(label) = directive.label {
        error.message.push_str("\nlabel: ");
        error.message.push_str(&label);
    }
    for note in directive.notes {
        error.message.push_str("\nnote: ");
        error.message.push_str(&note);
    }
    error
}

#[derive(Default)]
struct Directive {
    message: Option<String>,
    label: Option<String>,
    notes: Vec<String>,
    bytes: usize,
}

impl Directive {
    fn read(&mut self, forest: &Forest, source: &str, range: TreeRange, name: &str) {
        let mut start = range.start;
        while start < range.end {
            let mut end = start;
            while end < range.end && !forest.punctuation(end, Punctuation::Comma) {
                end = forest.after(end);
            }
            let entry = option(forest, source, TreeRange { start, end });
            if let Some((kind, value)) = entry
                && let Some(token) = forest.token(value)
                && let Ok(Some(Value::String(value))) = literal::interpret(source, token)
                && let Ok(value) = std::str::from_utf8(&value)
                && let Some(text) = format_template(
                    value,
                    name,
                    (64 * 1024 * 1024_usize).saturating_sub(self.bytes),
                )
            {
                self.bytes += text.len();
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
}

fn format_template(mut template: &str, name: &str, limit: usize) -> Option<String> {
    let mut text = String::with_capacity(template.len().min(limit));
    while let Some(index) = template.find(['{', '}']) {
        append(&mut text, &template[..index], limit)?;
        let brace = char::from(template.as_bytes()[index]);
        template = &template[index + 1..];
        if let Some(rest) = template.strip_prefix(brace) {
            append(&mut text, &template[..1], limit)?;
            template = rest;
        } else if brace == '{' {
            template = template.strip_prefix("This}")?;
            append(&mut text, name, limit)?;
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
