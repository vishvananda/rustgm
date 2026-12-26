use super::{
    Application, Argument, Assumptions, Checker, Conditions, ConstArgument, DefId, HeaderMatch,
    NonZeroU32, Region, RegionUnit, Result, Site, TraitProof, TypeId, Types, regions,
};

use crate::names::types::declarations::traits::ProofContext;

impl TraitProof {
    pub(in crate::names::types::declarations::traits) fn complete_alias_premise(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        owner: DefId,
        applied: &mut HeaderMatch,
        witness: NonZeroU32,
        (written, aliases): (Region, &[Region]),
    ) -> Result<Option<Region>> {
        if self.next_witness.is_some_and(|end| end > witness)
            || !applied.arguments.iter().all(|&actual| match actual {
                Argument::Type(ty) => terms.root(ty).concrete().is_some(),
                Argument::Const(value) => {
                    !matches!(terms.const_root(value), ConstArgument::Infer(_))
                }
            })
        {
            return Ok(None);
        }
        checker.spend_trait_work(source)?;
        let saved_scope = (self.next_witness, self.witness_mode);
        let term_checkpoint = terms.checkpoint();
        let type_checkpoint = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let status = self.complete_projection_header(
            (checker, source, terms),
            assumptions,
            owner,
            applied,
            (None, 0),
        );
        let opened = match self.equalities.as_slice() {
            &[(source, target)]
                if matches!(status, Ok(Conditions::Complete))
                    && self.next_witness.is_none()
                    && self.requirements.is_empty()
                    && source == written
                    && regions::universal_alias_index(aliases, target).is_some() =>
            {
                Some(target)
            }
            _ => None,
        };
        terms.resolve_checkpoint(term_checkpoint, opened.is_some());
        if opened.is_none() {
            if revision == checker.type_publication_revision() {
                checker.typed.types.rewind(type_checkpoint);
            }
            (self.next_witness, self.witness_mode) = saved_scope;
            self.requirements.clear();
            self.equalities.clear();
        }
        status.map(|_| opened)
    }

    // A caller's trait arguments are outside any callback binders entered
    // while normalizing the goal. Match in the goal's scope while keeping
    // the caller's original application as evidence.
    pub(super) fn scope_assumption(
        &mut self,
        types: &mut Types,
        application: Application,
    ) -> Application {
        let binders = self.premise_binders;
        // A caller's lifetime may occur only in Self or in a type
        // argument, as in &'a A: Neg<Output = A>.
        if binders == 0 || application.has_closed_regions(types) {
            return application;
        }
        let scratch = self.projection_regions.get_or_insert_with(Box::default);
        scratch.reset();
        scratch.application(types, application, &|region, nesting| match region {
            Region::Bound { depth, .. } if depth >= nesting => {
                regions::substitute::shift(region, binders)
            }
            _ => region,
        })
    }

    // An associated type read from a caller assumption lives outside any
    // binders entered while normalizing the goal. Shift its free caller
    // regions into the goal's scope.
    pub(super) fn assumed_equation_result(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        matched: Application,
        member: DefId,
    ) -> Result<Option<TypeId>> {
        let original = checker.typed.types.intern(matched.projection(member));
        let result = match assumptions.equation_result(&checker.typed.types, original) {
            Some(result) => Some(result),
            None if checker.for_lowir => assumptions
                .opaque_result_facts(checker, source, matched.subject)?
                .and_then(|facts| facts.equation_result(&checker.typed.types, original)),
            None => None,
        };
        let Some(result) = result else {
            return Ok(None);
        };
        let binders = self.premise_binders;
        if binders == 0 || !checker.typed.types.has_regions(result) {
            return Ok(Some(result));
        }
        let scratch = self.projection_regions.get_or_insert_with(Box::default);
        Ok(Some(scratch.lift_free_regions(
            &mut checker.typed.types,
            result,
            binders,
        )))
    }

    pub(in crate::names::types::declarations::traits) fn rebase_projection_application(
        &mut self,
        types: &mut Types,
        application: Application,
        env: &regions::substitute::Substitution<'_>,
    ) -> Application {
        let scratch = self.projection_regions.get_or_insert_with(Box::default);
        scratch.reset();
        application.substitute_regions(types, scratch, env)
    }

    pub(in crate::names::types::declarations::traits) fn open_projection_lifetimes(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        matched: &[Region],
        witness_base: NonZeroU32,
        unit: &mut RegionUnit,
    ) -> Result<Vec<Region>> {
        let mut lifetimes = Vec::with_capacity(matched.len());
        self.open_projection_slots(checker, source, matched, witness_base, unit, |_, region| {
            lifetimes.push(region);
        })?;
        Ok(lifetimes)
    }

    pub(in crate::names::types::declarations::traits) fn open_projection_slots(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        matched: &[Region],
        witness_base: NonZeroU32,
        unit: &mut RegionUnit,
        mut retain: impl FnMut(usize, Region),
    ) -> Result<()> {
        self.next_witness = Some(unit.next);
        for (index, &region) in matched.iter().enumerate() {
            if matches!(region, Region::Pending(id) if id >= witness_base && id < unit.next) {
                // This slot occurred only in a premise, so matching had
                // no caller region to equate it to.
                retain(index, region);
                continue;
            }
            // The completed match already related every occurrence of this
            // slot. One equation rebases all those occurrences for the proof.
            let witness = self.witness_region(checker, source)?;
            self.equalities.push((region, witness));
            retain(index, witness);
        }
        self.publish_witnesses(source, unit, &mut checker.typed.regions);
        Ok(())
    }

    pub(in crate::names::types::declarations::traits) fn rebase_projection_subject(
        &mut self,
        types: &mut Types,
        subject: TypeId,
        arguments: &[Region],
    ) -> TypeId {
        let scratch = self.projection_regions.get_or_insert_with(Box::default);
        scratch.reset();
        scratch.apply(
            types,
            subject,
            0,
            &regions::substitute::Substitution {
                arguments,
                captures: &[],
                remove_binder: false,
            },
        )
    }
}
