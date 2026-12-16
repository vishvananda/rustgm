use crate::source::Diagnostic;

use super::{
    Context, Error, ExpansionError, FileId, MacroId, MacroKind, Session, TokenKind, source_bindings,
};

const MISMATCH: &str = "no macro rule matches this invocation";

impl Session<'_> {
    pub(super) fn matcher_diagnostic(
        &self,
        file: FileId,
        error: Diagnostic,
        context: Context,
        selected: MacroId,
    ) -> ExpansionError {
        if error.message != MISMATCH {
            return self.diagnostic(file, error, Some(context));
        }
        let MacroKind::Declarative { site, .. } = self.expansion.records[selected as usize].kind
        else {
            return self.diagnostic(file, error, Some(context));
        };
        let Some(&(at, group)) = self.mismatch_diagnostics.get(&site) else {
            return self.diagnostic(file, error, Some(context));
        };
        let feature = "diagnostic_on_unmatched_args";
        if !self.graph.requests_feature(feature)
            && !self.expansion.permits_feature(site.file, at, feature)
        {
            return self.diagnostic(file, error, Some(context));
        }
        let definition = self.graph.modules.file(site.file);
        let macro_name = self
            .graph
            .names
            .get(self.expansion.records[selected as usize].name);
        let source = &definition.source;
        let mut arguments = definition.arena.forest.group_contents(group);
        let (mut message, mut label, mut notes) = (None, None, Vec::new());
        while let Some((_, key)) = arguments.next() {
            let key = source.spelling(key.span);
            let value = if arguments.eat(source, TokenKind::Punctuation, "=") {
                arguments.next().and_then(|(token, _)| {
                    source_bindings::string_value(definition, token)
                        .and_then(|value| render_template(&value, macro_name))
                })
            } else {
                None
            };
            if let Some(value) = value {
                match key {
                    "message" => {
                        message.get_or_insert(value);
                    }
                    "label" => {
                        label.get_or_insert(value);
                    }
                    "note" => notes.push(value),
                    _ => {}
                }
            }
            while arguments.peek().is_some() && !arguments.eat(source, TokenKind::Punctuation, ",")
            {
                arguments.next();
            }
        }
        let mut text = message.unwrap_or_else(|| MISMATCH.into());
        if let Some(label) = label {
            text.push_str("\nlabel: ");
            text.push_str(&label);
        }
        for note in notes {
            text.push_str("\nnote: ");
            text.push_str(&note);
        }
        let error = Error::new(file, error.offset, text);
        self.expansion.diagnostic(self.graph, error, Some(context))
    }
}

fn render_template(text: &str, macro_name: &str) -> Option<String> {
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '{'
            && let Some(tail) = chars.as_str().strip_prefix("This}")
        {
            chars = tail.chars();
            result.push_str(macro_name);
        } else {
            if matches!(ch, '{' | '}') && chars.next() != Some(ch) {
                return None;
            }
            result.push(ch);
        }
    }
    Some(result)
}
