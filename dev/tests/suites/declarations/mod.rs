//! Maintainer integration suites for declarations.
#[path = "../../aggregate_bounds.rs"]
mod aggregate_bounds;
#[path = "../../harness/check_types.rs"]
pub(crate) mod check_types;
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../constructor_promotions.rs"]
mod constructor_promotions;
#[path = "../../harness/executable.rs"]
pub(crate) mod executable;
#[path = "../../layouts_cli.rs"]
mod layouts_cli;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
#[path = "../../size_declarations.rs"]
mod size_declarations;
#[path = "../../tail_coercions.rs"]
mod tail_coercions;
#[path = "../../tail_constraints.rs"]
mod tail_constraints;
#[path = "../../tail_overlap.rs"]
mod tail_overlap;
#[path = "../../tuple_coercion_order.rs"]
mod tuple_coercion_order;
#[path = "../../unsized_storage.rs"]
mod unsized_storage;
#[path = "../../wide_constraints.rs"]
mod wide_constraints;
