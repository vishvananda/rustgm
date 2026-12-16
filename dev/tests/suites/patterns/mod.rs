//! Maintainer integration suites for patterns.
#[path = "../../borrowed_patterns.rs"]
mod borrowed_patterns;
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../conditional_patterns.rs"]
mod conditional_patterns;
#[path = "../../constant_patterns.rs"]
mod constant_patterns;
#[path = "../../constructor_coverage.rs"]
mod constructor_coverage;
#[path = "../../constructor_matches.rs"]
mod constructor_matches;
#[path = "../../dynamic_pattern_loans.rs"]
mod dynamic_pattern_loans;
#[path = "../../dynamic_patterns.rs"]
mod dynamic_patterns;
#[path = "../../float_patterns.rs"]
mod float_patterns;
#[path = "../../guard_matches.rs"]
mod guard_matches;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../negative_literal_patterns.rs"]
mod negative_literal_patterns;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
#[path = "../../slice_patterns.rs"]
mod slice_patterns;
#[path = "../../harness/warning_contracts.rs"]
pub(crate) mod warning_contracts;
