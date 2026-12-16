//! Maintainer integration suites for linking.
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../ffi_dependencies.rs"]
mod ffi_dependencies;
#[path = "../../harness/host_objects.rs"]
pub(crate) mod host_objects;
#[path = "../../llvm_calls.rs"]
mod llvm_calls;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../option_abi.rs"]
mod option_abi;
