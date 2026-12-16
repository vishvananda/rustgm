//! Maintainer integration suites for inference.
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../harness/executable.rs"]
pub(crate) mod executable;
#[path = "../../inferred_parent_proofs.rs"]
mod inferred_parent_proofs;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
