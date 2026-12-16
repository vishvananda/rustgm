use super::{
    Application, Assumptions, Checker, Evidence, Goal, Outcome, Predicate, Result, Site, Terms,
    TraitProof, TypedCrate, WitnessMode, regions,
};

impl TraitProof {
    pub(in crate::names::types) fn prove_application(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: Application,
        regions: &mut regions::Proof,
    ) -> Result<bool> {
        self.check_application(checker, source, terms, assumptions, goal, regions)
            .map(|result| result.is_some())
    }

    pub(in crate::names::types) fn check_application(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: Application,
        regions: &mut regions::Proof,
    ) -> Result<Option<Evidence>> {
        self.check_declaration_application(
            checker,
            source,
            terms,
            assumptions,
            goal,
            regions,
            false,
        )
    }

    pub(in crate::names::types) fn prove_opened_declaration(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: Application,
        regions: &mut regions::Proof,
    ) -> Result<bool> {
        self.check_declaration_application(checker, source, terms, assumptions, goal, regions, true)
            .map(|evidence| evidence.is_some())
    }

    pub(in crate::names::types::declarations::traits) fn check_declaration_application(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: Application,
        regions: &mut regions::Proof,
        open: bool,
    ) -> Result<Option<Evidence>> {
        self.check_declaration_application_at(
            checker,
            source,
            terms,
            assumptions,
            goal,
            regions,
            (open, 0),
        )
    }

    pub(in crate::names::types::declarations::traits) fn check_declaration_application_at(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: Application,
        regions: &mut regions::Proof,
        (open, depth): (bool, u32),
    ) -> Result<Option<Evidence>> {
        let goal = Goal::from_application(&checker.typed.types, goal);
        self.check_declaration_goal(
            checker,
            source,
            terms,
            assumptions,
            goal,
            regions,
            (open, depth),
        )
    }

    pub(in crate::names::types::declarations::traits) fn check_declaration_goal(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: Goal,
        regions: &mut regions::Proof,
        (open, depth): (bool, u32),
    ) -> Result<Option<Evidence>> {
        terms.reset();
        self.requirements.clear();
        self.equalities.clear();
        self.witness_mode = if open && checker.inspect_semantics {
            WitnessMode::Fresh
        } else {
            WitnessMode::Matched
        };
        self.next_witness = Some(regions.declaration_witness_base());
        self.start_quantified_witnesses(depth);
        let mut outcome = self.select(checker, source, terms, assumptions, &goal)?;
        if self.witness_mode == WitnessMode::Opened
            && matches!(outcome, Outcome::Missing | Outcome::Deferred)
        {
            self.witness_mode = WitnessMode::Matched;
            outcome = self.select(checker, source, terms, assumptions, &goal)?;
        }
        let Outcome::Proven(evidence) = outcome else {
            return Ok(None);
        };
        // Impl lifetimes absent from the matching inputs are existential.
        // Keep them in this declaration proof even if earlier predicates
        // have already allocated rigid parameter or placeholder nodes.
        self.register_region_witnesses(regions, source)?;
        self.require_regions(&checker.typed, source, regions);
        Ok(Some(evidence))
    }

    pub(super) fn require_regions(
        &self,
        typed: &TypedCrate,
        source: Site,
        regions: &mut regions::Proof,
    ) {
        for &requirement in &self.requirements {
            regions.predicate(typed, requirement, false, source);
        }
        for &(left, right) in &self.equalities {
            regions.predicate(typed, Predicate::Region(left, right), false, source);
            regions.predicate(typed, Predicate::Region(right, left), false, source);
        }
    }
}
