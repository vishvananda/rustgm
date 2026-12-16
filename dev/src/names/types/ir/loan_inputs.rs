//! The loan verifier reads the completed region proof. Keep inference,
//! source diagnostics and type traversal on this side of the boundary.
use super::super::{
    ExpansionError, Graph, Result, TypedCrate,
    regions::{Equivalence, Proof, types::Walk},
    store::{Region, Shape},
};
use super::{
    DefId, Model, Site, TypeId,
    loans::{LoanInspection, Verifier},
};
pub(super) mod drop_regions;

pub(super) type Check<T> = std::result::Result<T, &'static str>;

pub(super) struct Budget(pub(super) usize);

impl Budget {
    pub(super) fn charge(&mut self, work: usize) -> Check<()> {
        self.0 = self
            .0
            .checked_sub(work)
            .ok_or("loan work budget exhausted")?;
        Ok(())
    }
}

impl Verifier {
    pub(super) fn body(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        model: &Model,
        proof: &Proof,
        inspection: Option<&mut LoanInspection>,
    ) -> Result<()> {
        let facts = LoanFacts { graph, proof };
        self.verify_body(typed, model, &facts, inspection)
    }
}

pub(super) struct LoanFacts<'a> {
    graph: &'a Graph,
    proof: &'a Proof,
}

impl LoanFacts<'_> {
    pub(super) fn error(&self, site: Site, message: impl Into<String>) -> ExpansionError {
        self.graph.type_diagnostic(site, message)
    }

    pub(super) fn mutable_static(&self, def: DefId) -> bool {
        self.graph.mutable_static(def)
    }

    pub(super) fn resolve(&self, region: Region) -> Option<u32> {
        self.proof.resolve(region)
    }

    pub(super) fn runtime_nodes(&self) -> (usize, u32) {
        self.proof.runtime_nodes()
    }

    pub(super) fn runtime_edges(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.proof.runtime_edges()
    }
}

#[derive(Default)]
pub(super) struct RuntimeClasses(Equivalence);

impl RuntimeClasses {
    pub(super) fn prepare(&mut self, facts: &LoanFacts<'_>) -> &[u32] {
        facts.proof.runtime_equivalence(&mut self.0);
        self.0.representatives()
    }

    pub(super) fn representative(&self, region: u32) -> u32 {
        self.0.representatives()[region as usize]
    }
}

/// Retain traversal caches across all uses in a body, exposing just free
/// regions. The signature walk can stop at its first relevant region.
#[derive(Default)]
pub(super) struct RegionWalk(Walk);

impl RegionWalk {
    pub(super) fn loan_use() -> Self {
        Self(Walk::loan_use())
    }

    pub(super) fn signature_export() -> Self {
        Self(Walk::signature_export())
    }

    pub(super) fn free(&mut self, typed: &TypedCrate, ty: TypeId) -> &[Region] {
        &self.0.summary(typed, ty).free
    }

    pub(super) fn check_budget(&self, message: &'static str) -> Check<()> {
        if self.0.exhausted {
            Err(message)
        } else {
            Ok(())
        }
    }

    pub(super) fn any_free_region(
        &mut self,
        typed: &TypedCrate,
        signature: TypeId,
        matches: impl FnMut(Region) -> bool,
    ) -> bool {
        self.0.any_free_region(typed, signature, matches)
    }
}
