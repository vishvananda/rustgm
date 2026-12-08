//! Typed control flow consumes solved semantic facts without repeating inference.
pub(crate) mod adapters;
pub mod assembly;
pub mod body_view;
pub mod bringup;
mod build;
#[path = "callsite_inputs.rs"]
mod callable_inputs;
mod caller_identity;
mod clone_factories;
pub(crate) mod clone_shims;
mod collection_factories;
pub(crate) mod conditional_inputs;
pub mod constants;
pub(crate) mod coroutines;
mod diagnostics;
pub(crate) mod operand_origins;
pub use diagnostics::BodyOrigins;
pub(crate) mod copy_requirements;
pub(crate) mod defining_cleanups;
pub(crate) mod dispatch;
pub mod drops;
pub(crate) mod factories;
pub(crate) mod generators;
pub mod instantiate;
pub mod invocation_entries;
pub mod ir;
pub(crate) mod iterator_factories;
pub(crate) mod lending;
pub(crate) mod length_methods;
pub(crate) mod pointers;
pub(crate) mod primitive_methods;
pub mod promote;
pub(crate) mod provided;
mod range_factories;
pub mod regions;
pub use crate::sema::scopes;
pub(crate) mod reborrow_inputs;
pub mod storage;
pub(crate) mod transported_originals;
pub(crate) mod vararg;

pub use build::build;
pub use build::concrete as build_concrete;
pub use build::templates;
pub(crate) use build::{concrete_selected, constructor_template, prepare_constructors};

/// Construction scope, never a body/call permission. Pending originals still lack proof.
#[derive(Clone, Copy, Default)]
pub(crate) enum Selection {
    #[default]
    Complete,
    Typed,
    CompilerOperations,
}
impl Selection {
    pub(crate) fn includes(
        self,
        facts: &crate::sema::model::Declarations,
        owner: crate::resolve::model::DefId,
    ) -> bool {
        matches!(self, Self::Complete | Self::CompilerOperations)
            || facts.typed_function_bodies.contains(&owner)
    }
}

/// Prepare source Copy and actual provided-member defining requirements for
/// this exact body and contract. Ordinary non-default bodies allocate nothing.
/// Requirements still need their region, ownership and active-cleanup proofs;
/// this grants no const execution or native cleanup permission.
/// # Errors
/// Rejects foreign body/contract identities, unvalidated roles, pending selection
/// and exhausted work. A missing Copy role remains an explicit read-time policy.
pub fn prepare_source_copy(
    facts: &mut crate::sema::model::Declarations,
    body: &ir::Body,
    contract: &mut regions::Contract,
) -> Result<(), String> {
    copy_requirements::prepare(facts, body, contract)
}
