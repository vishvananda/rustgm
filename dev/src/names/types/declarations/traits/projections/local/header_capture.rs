use super::{
    Application, CallableHeaders, Checker, Goal, HeaderMatch, Implementation, LocalProjections,
    Predicate, Region, RegionFact, RegionUnit, Result, Site, Terms, TraitProof, TypeId,
    complete_projection_arguments,
};
use crate::names::types::regions::scoped_proofs::Position;

impl LocalProjections {
    pub(super) fn retain_captured_header(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, goal): (Site, &Goal),
        (implementation, applied, template): (Implementation, &mut HeaderMatch, TypeId),
        unit: &mut RegionUnit,
    ) -> Result<bool> {
        if implementation.universals == 0
            || !checker
                .owner_predicates(implementation.owner)
                .iter()
                .all(|&(_, predicate)| matches!(predicate, Predicate::Region(..)))
            || !complete_projection_arguments(checker, source, terms, &mut applied.arguments)?
        {
            return Ok(false);
        }
        let Some(actual) = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?
        else {
            return Ok(false);
        };
        let headers = self.callable_headers.get_or_insert_with(Box::default);
        headers.retain_captured_header(
            checker,
            terms,
            &mut self.proof,
            (source, actual),
            (implementation, applied, template),
            unit,
        )?;
        Ok(true)
    }
}

impl CallableHeaders {
    fn retain_captured_header(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        proof: &mut TraitProof,
        (source, actual): (Site, Application),
        (implementation, applied, template): (Implementation, &mut HeaderMatch, TypeId),
        unit: &mut RegionUnit,
    ) -> Result<()> {
        let first = unit.next;
        let start = Position::body(&checker.typed, first.get());
        let opened = self.quantify(
            checker,
            source,
            terms,
            proof,
            unit,
            implementation,
            (&applied.arguments, None),
        )?;
        let goal = Goal::from_application(&checker.typed.types, actual);
        proof.compare_opened_projection_header(checker, source, terms, &opened, &goal)?;
        let typed = &mut checker.typed;
        let facts = &mut typed.regions;
        let mut inline = [Region::Erased; 4];
        let mut len = 0;
        self.signature_inputs.clear();
        facts.extend(
            typed
                .types
                .region_lists
                .get(actual.lifetimes)
                .iter()
                .copied()
                .chain(proof.equalities.iter().map(|&(actual, _)| actual))
                .filter(|&region| {
                    if !matches!(region, Region::Pending(_)) || inline[..len].contains(&region) {
                        return false;
                    }
                    if let Some(slot) = inline.get_mut(len) {
                        *slot = region;
                        len += 1;
                        true
                    } else {
                        self.signature_inputs.insert(region)
                    }
                })
                .map(|region| RegionFact::equality(unit.root, source, region, region)),
        );
        facts.extend(
            proof
                .equalities
                .drain(..)
                .filter(|&(actual, witness)| actual != witness)
                .map(|(actual, witness)| RegionFact::equality(unit.root, source, actual, witness)),
        );

        // Matching can reserve a slot for a lifetime absent from the
        // header. Use the corresponding slot of this complete opening.
        for (actual, &witness) in applied.lifetimes.iter_mut().zip(&self.lifetimes) {
            if matches!(*actual, Region::Pending(slot) if slot >= first) {
                *actual = witness;
            }
        }
        proof.retain_projection_region_requirements(
            checker.owner_predicates(implementation.owner),
            &self.lifetimes,
        );
        checker.typed.contracts.uses.extend(
            proof
                .requirements
                .drain(..)
                .map(|predicate| (unit.root, source, predicate)),
        );
        proof.rebase_projection_subject(&mut checker.typed.types, template, &self.lifetimes);
        super::super::ranked_signature::retain_scope(&mut checker.typed, unit, source, start);
        Ok(())
    }
}
