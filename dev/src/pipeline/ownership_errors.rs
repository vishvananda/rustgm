//! Combine an ownership failure with the selected type's diagnostic metadata.
use crate::{borrow, resolve::expansion::Report, sema::model::Declarations};

/// Apply the directive for the actual type of a consumed local.
#[must_use]
pub fn render_borrow_error(
    report: &Report,
    facts: &Declarations,
    mut error: borrow::Error,
) -> borrow::Error {
    if let Some(ty) = error.moved
        && let Some(message) = facts.moved_value_diagnostic(report, ty, &error.message)
    {
        error.message = message;
    }
    error
}
