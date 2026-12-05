//! A failed declarative matcher uses the actual macro's diagnostic attribute.
use super::{Definition, Error, FileId, Package};
use crate::{
    expand::macros::matcher::UNMATCHED_RULES, lex::token::LexError, resolve::rewording::Diagnostic,
};

#[cold]
pub(super) fn diagnostic(
    package: &Package,
    definition: &Definition,
    file: FileId,
    failure: LexError,
) -> Error {
    let Some(key) = definition
        .node
        .filter(|_| failure.message == UNMATCHED_RULES)
    else {
        return Error::at(file, failure.offset, failure.message);
    };
    let name = package.names.get(definition.name);
    match Diagnostic::UnmatchedArgs.render(package, key, failure.message, |argument| {
        (argument == "This").then(|| name.to_owned())
    }) {
        Ok(Some(message)) => Error::at(file, failure.offset, message),
        Ok(None) => Error::at(file, failure.offset, failure.message),
        Err(error) => error,
    }
}
