//! Maintainer integration suites for closures.
#[path = "../../captured_dispatch.rs"]
mod captured_dispatch;
#[path = "../../harness/checked_sources.rs"]
pub(crate) mod checked_sources;
#[path = "../../closure_lifetimes.rs"]
mod closure_lifetimes;
#[path = "../../closure_safety.rs"]
mod closure_safety;
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../erased_callables.rs"]
mod erased_callables;
#[path = "../../erased_dispatch.rs"]
mod erased_dispatch;
#[path = "../../harness/executable.rs"]
pub(crate) mod executable;
#[path = "../../invocation_projections.rs"]
mod invocation_projections;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../polymorphic_outputs.rs"]
mod polymorphic_outputs;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
#[path = "../../scoped_shape_inputs.rs"]
mod scoped_shape_inputs;
