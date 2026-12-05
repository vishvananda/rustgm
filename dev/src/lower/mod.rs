//! Mechanical lowering consumes typed body selections and emits each demanded function once.
mod address;
pub mod alignment;
mod allocator_shim;
mod arithmetic;
mod bit_kernels;
mod boxes;
mod casts;
mod cleanup;
pub mod constant_view;
mod context;
mod crate_originals;
mod data;
mod function;
mod global_assembly;
pub mod instances;
mod intrinsics;
pub mod linkage;
mod llvm_calls;
pub(crate) mod local_runtime;
mod remainder;
mod roots;
mod runtime_cleanup;
mod transported_source;
pub use roots::Roots;
mod virtual_dispatch;

use crate::{borrow::Checked, lowir::program, resolve::model::DefId, sema::model::Declarations};
pub struct Error {
    pub node: Option<crate::body::ir::ProofSite>,
    pub message: &'static str,
}

/// Construct typed `LowIR` from combined borrow proofs, including the entry adapter.
///
/// # Errors
/// Diagnoses unsupported demanded representations and inconsistent typed facts.
pub fn build(
    facts: &mut Declarations,
    bodies: &Checked<'_>,
    entry: DefId,
) -> Result<program::Program, Error> {
    build_roots(facts, bodies, Roots::executable(entry))
}
/// Lower checked executable or entry-free library roots, including registry exports.
/// # Errors
/// Preserves representation, demand and bounded export diagnostics.
pub fn build_roots(
    facts: &mut Declarations,
    bodies: &Checked<'_>,
    roots: Roots<'_>,
) -> Result<program::Program, Error> {
    let exports = roots::exports(facts, roots.exports).map_err(|message| Error {
        node: bodies
            .program()
            .bodies
            .first()
            .map(|body| body.source.root_site()),
        message,
    })?;
    build_exact_roots(facts, bodies, exports.selected(roots.entry))
}
pub(crate) fn build_exact_roots(
    facts: &mut Declarations,
    bodies: &Checked<'_>,
    roots: roots::Selected<'_>,
) -> Result<program::Program, Error> {
    let program = bodies.program();
    alignment::check(facts, program)?;
    context::build(facts, bodies, roots)
}
/// Lower an assembled proof in demand order, releasing each body and cleanup
/// plan once it is emitted. Emission order and identities are unchanged.
pub(crate) fn build_assembled(
    facts: &mut Declarations,
    assembled: crate::borrow::incremental::Assembled,
    roots: roots::Selected<'_>,
) -> Result<program::Program, Error> {
    let (program, mut destruction, forwarding) = assembled.into_lowering();
    alignment::check(facts, &program)?;
    let plans = destruction
        .as_deref_mut()
        .map(crate::borrow::destruction::Proof::take_plans);
    context::build_owned(
        facts,
        program.bodies,
        destruction.as_deref(),
        plans,
        &forwarding,
        roots,
    )
}
