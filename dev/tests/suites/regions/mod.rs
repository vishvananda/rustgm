//! Maintainer integration suites for regions.
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../harness/executable.rs"]
pub(crate) mod executable;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
#[path = "../../result_lifetimes.rs"]
mod result_lifetimes;
#[path = "../../return_regions.rs"]
mod return_regions;
