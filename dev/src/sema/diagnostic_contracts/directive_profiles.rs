//! Validate the source directives that describe a failed call or macro match.
use super::attribute_directives::{OptionKind, Parser};
use crate::{
    resolve::{
        expansion::Report,
        package::{Error, ModuleId},
        rewording::Diagnostic,
        unit::{FileId, NodeKey},
    },
    sema::model::Declarations,
    support::{diagnostics::WarningCode, hash::HashMap},
    syntax::{
        ast::Kind,
        attribute::{Attribute, Input},
        item::ItemKind,
        token_tree::Forest,
    },
};

/// Crate requests only control diagnostic metadata; no operation is authorized.
#[derive(Default)]
pub(super) struct Requests(HashMap<(ModuleId, Diagnostic), bool>);
impl Requests {
    fn enabled(
        &mut self,
        report: &Report,
        file: FileId,
        directive: Diagnostic,
    ) -> Result<bool, Error> {
        let package = &report.package;
        let key = (package.file_crate_root(file), directive);
        if let Some(&enabled) = self.0.get(&key) {
            return Ok(enabled);
        }
        let enabled = package.requested_diagnostic(file, directive)?;
        self.0.insert(key, enabled);
        Ok(enabled)
    }
}

pub(super) fn validate_literals(
    file: FileId,
    source: &str,
    attribute: Attribute,
    forest: &Forest,
) -> Result<(), Error> {
    let range = match attribute.input {
        Input::Delimited(group) => forest.children(group),
        Input::Equals(range) => Some(range),
        Input::Empty | Input::Doc(_) => None,
    };
    if let Some(range) = range {
        // Flat retained input visits each actual token, including nested groups,
        // once. Disabled owners still require valid literal escapes.
        for index in range.start..range.end {
            if let Some(token) = forest.token(index) {
                crate::literal::validate_attribute_text(source, token)
                    .map_err(|error| Error::at(file, error.offset, error.message))?;
            }
        }
    }
    Ok(())
}

pub(super) fn defer(
    report: &Report,
    facts: &mut Declarations,
    key: NodeKey,
    attribute: Attribute,
    forest: &Forest,
    requests: &mut Requests,
) -> Result<bool, Error> {
    let file = key.file;
    let source = report.package.units[file.0 as usize].source.text();
    let Some(directive) = Diagnostic::from_path(attribute, forest, source) else {
        return Ok(false);
    };
    if attribute.unsafe_wrapper {
        return Err(Error::at(
            file,
            attribute.span.start,
            "diagnostic directive cannot use an unsafe attribute wrapper",
        ));
    }
    validate_literals(file, source, attribute, forest)?;
    facts.require_lint_context(report)?;
    if !report.package.lint_cap().suppresses_lints() {
        // The pinned handlers ignore metadata when their crate feature is absent;
        // allow_internal_unstable does not enable any diagnostic handler.
        if !requests.enabled(report, file, directive)? {
            return Ok(true);
        }
        let mut parser = Parser::new(report, facts, key, attribute, forest);
        check_owner(&mut parser, directive)?;
        check_options(&mut parser, attribute, directive)?;
    }
    Ok(true)
}

fn check_owner(parser: &mut Parser<'_, '_>, directive: Diagnostic) -> Result<(), Error> {
    let ast = &parser.report.package.unit(parser.key.file).configured.ast;
    let mut node = parser.key.node;
    while let Kind::Attributed { value, .. } = ast.node(node).kind {
        node = value;
    }
    let item = if let Kind::Item(index) = ast.node(node).kind {
        ast.items.get(index as usize).map(|item| item.kind)
    } else {
        None
    };
    let invalid = match directive {
        Diagnostic::Const
            if !matches!(
                item,
                Some(ItemKind::Impl {
                    constant: false,
                    trait_path: Some(_),
                    ..
                })
            ) =>
        {
            Some("on_const requires a non-const trait implementation")
        }
        Diagnostic::UnmatchedArgs
            if !matches!(
                item,
                Some(ItemKind::MacroRules { .. } | ItemKind::DeclarativeMacro { .. })
            ) =>
        {
            Some("on_unmatched_args requires a macro definition")
        }
        Diagnostic::Move
            if !matches!(
                item,
                Some(ItemKind::Struct { .. } | ItemKind::Enum { .. } | ItemKind::Union { .. })
            ) =>
        {
            Some("on_move requires a struct, enum or union definition")
        }
        _ => None,
    };
    if let Some(message) = invalid {
        parser.warn(WarningCode::MisplacedDiagnosticAttributes, message)?;
    }
    Ok(())
}

fn check_options(
    parser: &mut Parser<'_, '_>,
    attribute: Attribute,
    directive: Diagnostic,
) -> Result<(), Error> {
    let Some(parts) = parser.option_parts(attribute)? else {
        return parser.warn(
            WarningCode::MalformedDiagnosticAttributes,
            "diagnostic directive requires a nonempty list",
        );
    };
    let mut seen = [false; 2];
    for part in parts {
        let Some((option, value)) = parser.option(part)? else {
            parser.warn(
                WarningCode::MalformedDiagnosticAttributes,
                "malformed diagnostic directive option",
            )?;
            continue;
        };
        let single = match option {
            OptionKind::Message => Some(0),
            OptionKind::Label => Some(1),
            OptionKind::Note => None,
        };
        if single.is_some_and(|index| std::mem::replace(&mut seen[index], true)) {
            parser.warn(
                WarningCode::MalformedDiagnosticAttributes,
                "duplicate diagnostic directive option",
            )?;
        }
        parser.charge(value.len(), 0)?;
        if !valid_format(&value, directive) {
            let message = match directive {
                Diagnostic::Const => "invalid on_const format literal",
                Diagnostic::UnmatchedArgs => "invalid on_unmatched_args format literal",
                Diagnostic::Move => "invalid on_move format literal",
            };
            parser.warn(WarningCode::MalformedDiagnosticFormatLiterals, message)?;
        }
    }
    Ok(())
}

fn valid_format(mut text: &str, directive: Diagnostic) -> bool {
    while let Some(index) = text.find(['{', '}']) {
        let brace = text.as_bytes()[index];
        text = &text[index + 1..];
        if text.as_bytes().first() == Some(&brace) {
            text = &text[1..];
            continue;
        }
        let Some((name, rest)) = text.split_once('}') else {
            return false;
        };
        if brace == b'}' || !valid_argument(name, directive) {
            return false;
        }
        text = rest;
    }
    true
}

fn valid_argument(name: &str, directive: Diagnostic) -> bool {
    if matches!(directive, Diagnostic::UnmatchedArgs) {
        return name == "This";
    }
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || unicode_ident::is_xid_start(first))
        && chars.all(unicode_ident::is_xid_continue)
}

#[cfg(test)]
#[path = "../../../tests/invariants/diagnostic_directives.rs"]
mod tests;
