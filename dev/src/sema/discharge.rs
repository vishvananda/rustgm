//! Closed consumers discharge retained evidence in an empty lifetime environment.
use super::model::Declarations;
use crate::types::{lifetime_proof::Obligations, outlives::Queries, relations::Constraints};

pub(crate) fn closed(
    facts: &Declarations,
    proof: &Obligations,
    failure: &'static str,
) -> Result<(), String> {
    quantified(facts, proof, 0, failure)
}

/// Discharge a query under only its declared root universals. No body-local
/// assumptions or caller variables are supplied to this proof.
pub(crate) fn quantified(
    facts: &Declarations,
    proof: &Obligations,
    universals: u32,
    failure: &'static str,
) -> Result<(), String> {
    if proof.is_empty() {
        return Ok(());
    }
    inputs(facts, proof, universals)?
        .solve()
        .map(|_| ())
        .map_err(|error| format!("{failure}: {error}"))
}

/// Keep a valid caller-dependent relation as debt. Only a fully independent
/// query can be discharged here, without granting new premises to its body.
pub(crate) fn try_quantified(
    facts: &Declarations,
    proof: &Obligations,
    universals: u32,
) -> Result<bool, &'static str> {
    if proof.is_empty() {
        return Ok(true);
    }
    if !proof.self_contained_in(&facts.types, universals)? {
        return Ok(false);
    }
    facts.charge_caller_inputs(proof.allocation_bytes().saturating_mul(4), 0)?;
    let constraints = inputs(facts, proof, universals)
        .map_err(|_| "independent lifetime proof has invalid requirements")?;
    match constraints.solve() {
        Ok(_) => Ok(true),
        Err(
            crate::types::region_graph::Error::Unsatisfied { .. }
            | crate::types::region_graph::Error::Verification { .. }
            | crate::types::region_graph::Error::Membership { .. },
        ) => Ok(false),
        Err(_) => Err("independent lifetime proof could not be discharged"),
    }
}

fn inputs<'a>(
    facts: &'a Declarations,
    proof: &Obligations,
    universals: u32,
) -> Result<Constraints<'a>, String> {
    let mut constraints = Constraints::new(
        &facts.types,
        &facts.lifetimes.variances,
        universals,
        1_000_000,
    )
    .map_err(|error| error.to_string())?;
    let mut queries = Queries::new(
        &facts.types,
        &facts.lifetimes.nominal_requirements,
        &facts.lifetimes.callables,
    );
    proof.require(&mut constraints, &mut queries)?;
    Ok(constraints)
}
