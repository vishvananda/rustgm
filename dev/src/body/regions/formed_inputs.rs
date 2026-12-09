//! Retain the implied bounds of inputs whose formation was already checked.
use super::{Contract, Declarations, Pair, TypeId};
use crate::{
    support::retained::Growth,
    types::{
        outlives::{ProjectionPair, Queries},
        parameters::{
            clauses::Clause,
            predicates::{Bound as Requirement, Predicate},
        },
        substitute::Bound,
    },
};

pub(in crate::body) fn retain_input_formation(
    facts: &mut Declarations,
    roots: impl Iterator<Item = TypeId>,
    contract: &mut Contract,
) -> Result<(), &'static str> {
    let mut queries = Queries::new(
        &facts.types,
        &facts.lifetimes.nominal_requirements,
        &facts.lifetimes.callables,
    );
    let mut projections = Vec::new();
    for ty in roots {
        let requirements = queries.symbolic_requirements(ty)?;
        if !requirements.scalars.parameters.is_empty() {
            return Err("formed concrete input retains generic argument requirements");
        }
        let regions = requirements.scalars.regions;
        let region_growth = Growth::vector::<Pair>(
            contract.assumptions.len(),
            contract.assumptions.capacity(),
            regions.len(),
        );
        let projection_growth = Growth::vector::<ProjectionPair>(
            projections.len(),
            projections.capacity(),
            requirements.projections.len(),
        );
        facts.pay_lowering_growth(
            region_growth.work.saturating_add(projection_growth.work),
            region_growth.bytes.saturating_add(projection_growth.bytes),
        )?;
        contract.assumptions.extend_from_slice(regions);
        projections.extend_from_slice(requirements.projections);
    }
    let clauses = Growth::vector::<Clause>(
        contract.type_assumptions.len(),
        contract.type_assumptions.capacity(),
        projections.len(),
    );
    facts.pay_lowering_growth(clauses.work, clauses.bytes)?;
    let mut folds = crate::support::hash::HashMap::default();
    for (projection, shorter) in projections {
        let ty = if projection.depth == 0 {
            projection.ty
        } else {
            folds
                .entry(projection.depth)
                .or_insert_with(|| Bound::lower(projection.depth))
                .apply(&mut facts.types, projection.ty)?
        };
        contract.type_assumptions.push(
            Predicate {
                ty,
                bound: Requirement::Outlives(shorter),
            }
            .into(),
        );
    }
    Ok(())
}
