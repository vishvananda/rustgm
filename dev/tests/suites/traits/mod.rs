//! Maintainer integration suites for traits.
#[path = "../../alias_obligations.rs"]
mod alias_obligations;
#[path = "../../auto_sources.rs"]
mod auto_sources;
#[path = "../../harness/check_types.rs"]
pub(crate) mod check_types;
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../declared_builtin_results.rs"]
mod declared_builtin_results;
#[path = "../../harness/executable.rs"]
pub(crate) mod executable;
#[path = "../../fundamental_coherence.rs"]
mod fundamental_coherence;
#[path = "../../guarantees.rs"]
mod guarantees;
#[path = "../../higher_ranked_aliases.rs"]
mod higher_ranked_aliases;
#[path = "../../impl_parameter_contracts.rs"]
mod impl_parameter_contracts;
#[path = "../../independent_assumptions.rs"]
mod independent_assumptions;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../negative_coherence.rs"]
mod negative_coherence;
#[path = "../../harness/observed_program.rs"]
pub(crate) mod observed_program;
#[path = "../../premise_contracts.rs"]
mod premise_contracts;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
#[path = "../../referent_bounds.rs"]
mod referent_bounds;
#[path = "../../result_bound_contracts.rs"]
mod result_bound_contracts;
#[path = "../../witness_sources.rs"]
mod witness_sources;
