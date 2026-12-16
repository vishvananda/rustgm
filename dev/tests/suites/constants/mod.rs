//! Maintainer integration suites for constants.
#[path = "../../harness/check_types.rs"]
pub(crate) mod check_types;
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../const_functions.rs"]
mod const_functions;
#[path = "../../constant_storage.rs"]
mod constant_storage;
#[path = "../../helpers/differential_cases.rs"]
pub(crate) mod differential_cases;
#[path = "../../discriminant_readiness.rs"]
mod discriminant_readiness;
#[path = "../../nan_constants.rs"]
mod nan_constants;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../nominal_constants.rs"]
mod nominal_constants;
#[path = "../../product_constants.rs"]
mod product_constants;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
#[path = "../../harness/warning_contracts.rs"]
pub(crate) mod warning_contracts;
