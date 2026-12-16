//! Maintainer integration suites for lowering.
#[path = "../../aggregate_lowering.rs"]
mod aggregate_lowering;
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../native_generic_aliases.rs"]
mod native_generic_aliases;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
#[path = "../../stream_assembly.rs"]
mod stream_assembly;
#[path = "../../thin_references.rs"]
mod thin_references;
#[path = "../../wide_references.rs"]
mod wide_references;
