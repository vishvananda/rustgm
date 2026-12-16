//! Maintainer integration suites for projections.
#[path = "../../harness/checked_sources.rs"]
pub(crate) mod checked_sources;
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../deferred_alias_projections.rs"]
mod deferred_alias_projections;
#[path = "../../harness/executable.rs"]
pub(crate) mod executable;
#[path = "../../field_results.rs"]
mod field_results;
#[path = "../../inferred_alias_projections.rs"]
mod inferred_alias_projections;
#[path = "../../inherited_result_abilities.rs"]
mod inherited_result_abilities;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../partial_projection_selection.rs"]
mod partial_projection_selection;
#[path = "../../projected_bound_arguments.rs"]
mod projected_bound_arguments;
#[path = "../../projected_bound_declarations.rs"]
mod projected_bound_declarations;
#[path = "../../projected_callable_arguments.rs"]
mod projected_callable_arguments;
#[path = "../../projected_impl_conditions.rs"]
mod projected_impl_conditions;
#[path = "../../projected_static_inputs.rs"]
mod projected_static_inputs;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
#[path = "../../recursive_results.rs"]
mod recursive_results;
#[path = "../../signature_projection_environments.rs"]
mod signature_projection_environments;
#[path = "../../stored_projections.rs"]
mod stored_projections;
#[path = "../../undetermined_goal_inputs.rs"]
mod undetermined_goal_inputs;
