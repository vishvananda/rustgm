use super::super::super::proof::AnnotationPremise;
use super::{
    Assumptions, Checker, DefId, DispatchEquation, EquationMatchWork, LocalProjections, Missing,
    Predicate, Region, RegionUnit, Result, Site, TypeId,
};
use crate::names::types::regions::substitute::Substituter;

#[derive(Default)]
pub(super) struct Comparisons {
    requests: Vec<Comparison>,
    bindings: Vec<Option<Region>>,
    occurrences: Vec<(u32, Region)>,
    witnesses: Vec<Region>,
    substitute: Substituter,
    equations: Option<Box<Equations>>,
}

#[derive(Default)]
struct Equations {
    original: DispatchEquation,
    comparison: EquationMatchWork,
}

struct Comparison {
    source: Site,
    bindings_end: u32,
    occurrences_end: u32,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Comparison>() == 16);

impl Comparisons {
    pub(super) fn resolve(
        &mut self,
        checker: &mut Checker<'_>,
        unit: &mut RegionUnit,
        assumptions: &Assumptions,
        (source, root, member): (Site, Site, DefId),
        premise: &AnnotationPremise,
        original: TypeId,
    ) -> Result<TypeId> {
        let bindings = premise.bindings();
        let occurrences = premise.occurrences();
        AnnotationPremise::publish(
            unit,
            &mut checker.typed.regions,
            source,
            (bindings, occurrences),
            true,
        )?;
        if assumptions.has_equations() {
            let result = self.resolve_equation(
                checker,
                unit,
                assumptions,
                (source, member, original),
                premise,
            )?;
            if result != original {
                return Ok(result);
            }
        }
        self.bindings.extend_from_slice(bindings);
        self.occurrences.extend_from_slice(occurrences);
        self.requests.push(Comparison {
            source: root,
            bindings_end: u32::try_from(self.bindings.len())?,
            occurrences_end: u32::try_from(self.occurrences.len())?,
        });
        Ok(original)
    }

    fn resolve_equation(
        &mut self,
        checker: &mut Checker<'_>,
        unit: &mut RegionUnit,
        assumptions: &Assumptions,
        (source, member, original): (Site, DefId, TypeId),
        premise: &AnnotationPremise,
    ) -> Result<TypeId> {
        let mark = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let equations = self.equations.get_or_insert_with(Box::default);
        let plain = !checker
            .projection_goal(original)
            .1
            .contains_projection(&checker.typed.types);
        let mut from_template = false;
        let mut recursive = !plain;
        let mut result = original;
        if plain {
            checker.spend_trait_work(source)?;
            let quantified = assumptions.dispatch_equation(
                checker,
                source,
                original,
                &mut equations.original,
            )?;
            result = quantified
                .or_else(|| assumptions.equation_result(&checker.typed.types, original))
                .unwrap_or(original);
            recursive = result != original && checker.typed.types.contains_projection(result);
            from_template = quantified.is_some() && !recursive;
        }
        if recursive {
            result = original;
            assumptions.normalize_equations(
                checker,
                source,
                std::slice::from_mut(&mut result),
                0,
            )?;
        }
        if result == original {
            return Ok(original);
        }
        // Open the equality comparison before interning the caller's result.
        // Reuse the successful template match for the caller's coordinates.
        let rewind = revision == checker.type_publication_revision();
        if rewind {
            checker.typed.types.rewind(mark);
        }
        let first = unit.next;
        premise.open(unit, &mut checker.typed.regions, source)?;
        self.witnesses.clear();
        self.witnesses
            .extend(Region::pending_between(first, unit.next));
        let Predicate::Trait(application) = premise.clause.ok_or(Missing("clause"))?.open(
            &mut checker.typed.types,
            &mut self.substitute,
            &self.witnesses,
        ) else {
            unreachable!()
        };
        let opened = LocalProjections::original(checker, member, application);
        let nested = if plain && !application.contains_projection(&checker.typed.types) {
            checker.spend_trait_work(source)?;
            assumptions
                .exact_equation(checker, source, opened, &mut equations.comparison)?
                .is_some_and(|ty| ty != opened && checker.typed.types.contains_projection(ty))
        } else {
            true
        };
        if nested {
            assumptions.normalize_equations(checker, source, &mut [opened], 0)?;
        }
        if rewind && from_template {
            return Ok(equations
                .original
                .rebuild_result(&mut checker.typed.types)?);
        }
        if rewind && recursive {
            result = original;
            assumptions.normalize_equations(
                checker,
                source,
                std::slice::from_mut(&mut result),
                0,
            )?;
        }
        Ok(result)
    }

    pub(super) fn finish(
        &mut self,
        checker: &mut Checker<'_>,
        unit: &mut RegionUnit,
    ) -> Result<()> {
        let mut first_binding = 0;
        let mut first_occurrence = 0;
        for request in self.requests.drain(..) {
            let binding_end = request.bindings_end as usize;
            let occurrence_end = request.occurrences_end as usize;
            AnnotationPremise::publish(
                unit,
                &mut checker.typed.regions,
                request.source,
                (
                    &self.bindings[first_binding..binding_end],
                    &self.occurrences[first_occurrence..occurrence_end],
                ),
                true,
            )?;
            first_binding = binding_end;
            first_occurrence = occurrence_end;
        }
        self.bindings.clear();
        self.occurrences.clear();
        Ok(())
    }
}
