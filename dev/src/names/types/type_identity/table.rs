use super::super::declarations::traits::{Assumptions, TraitProof};
use super::super::regions::{self, Predicate, substitute::Substituter};
use super::super::terms::Terms;
use super::{Checker, HashMap, Region, Result, Shape, Site, TypeId, TypedCrate};

#[derive(Default)]
pub(in crate::names::types) struct Proofs {
    cache: HashMap<(TypeId, TypeId), bool>,
    types: Terms,
    substitutions: Substituter,
    traits: TraitProof,
    regions: regions::Proof,
}

impl Checker<'_> {
    pub(in crate::names::types) fn prove_reflected_table(
        &mut self,
        source: Site,
        concrete: TypeId,
        object: TypeId,
    ) -> Result<bool> {
        let mut work = self.object_reflection.take().unwrap_or_default();
        let result = work.check(self, source, concrete, object);
        self.object_reflection = Some(work);
        result
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn demand_reflected_table(
        &mut self,
        source: Site,
        concrete: TypeId,
        object: TypeId,
    ) {
        self.reflected_tables
            .get_or_insert_with(Box::default)
            .push_back((source, concrete, object));
    }
}

impl Proofs {
    fn check(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        concrete: TypeId,
        object: TypeId,
    ) -> Result<bool> {
        if let Some(&proved) = self.cache.get(&(concrete, object)) {
            return Ok(proved);
        }
        let proved = self.prove(checker, source, concrete, object)?;
        if proved {
            checker
                .typed
                .demand_reflected_table(source, concrete, object);
        }
        self.cache.insert((concrete, object), proved);
        Ok(proved)
    }

    fn prove(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        concrete: TypeId,
        object: TypeId,
    ) -> Result<bool> {
        let types = &mut checker.typed.types;
        if !types.sized(concrete) {
            return Ok(false);
        }
        let static_region = |region, _| match region {
            Region::Erased | Region::Pending(_) => Region::Static,
            _ => region,
        };
        self.substitutions.reset();
        let concrete = self
            .substitutions
            .rewrite(types, concrete, 0, &static_region);
        let object = self.substitutions.rewrite(types, object, 0, &static_region);
        let Shape::Object(_, bounds) = types.get(object) else {
            return Err(checker.error(source, "trait reflection requires a dynamic trait type"));
        };
        let count = types.object_bound_list(bounds).len();
        self.regions.start(0, 0, &[]);
        self.types.reset();
        let assumptions = Assumptions::default();
        for index in 0..count {
            let types = &mut checker.typed.types;
            let bound = types.object_bound_list(bounds)[index];
            let Some(clause) = types.object_clause(concrete, bound) else {
                continue;
            };
            let proved = if clause.regions != 0 {
                self.traits.prove_quantified_requirement(
                    checker,
                    source,
                    &mut self.types,
                    &assumptions,
                    clause,
                    &mut self.regions,
                )?
            } else {
                match clause.predicate {
                    Predicate::Trait(goal) => self.traits.prove_application(
                        checker,
                        source,
                        &mut self.types,
                        &assumptions,
                        goal,
                        &mut self.regions,
                    )?,
                    Predicate::ProjectionEq(left, right) => self.traits.prove_projection_equality(
                        checker,
                        source,
                        &assumptions,
                        (left, right),
                        &mut self.regions,
                    )?,
                    _ => unreachable!(),
                }
            };
            if !proved {
                return Ok(false);
            }
        }
        Ok(self.regions.check(checker.graph, source).is_ok())
    }
}
