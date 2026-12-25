use super::{
    Application, Assumptions, Candidate, Checker, Conditions, Evidence, Goal, Head, List, Outcome,
    Predicate, Result, Shape, Site, Terms, TraitProof, TypeId, regions,
};

impl Assumptions {
    // When a ground, region-free trait premise (e.g. `where u64: KnownLayout`)
    // shadows a global implementation without an associated-type equation,
    // normalize `<u64 as KnownLayout>::Out` via the global implementation.
    pub(super) fn resolve_ground_assumed_projection(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        projection: TypeId,
        nesting: u32,
    ) -> Result<Option<TypeId>> {
        if nesting != 0 || checker.typed.traits.results.is_none() || self.seen.is_empty() {
            return Ok(None);
        }
        let types = &checker.typed.types;
        let Shape::Projection(member, subject, lifetimes, arguments) = types.get(projection) else {
            return Ok(None);
        };
        if checker.family(member).is_some()
            || lifetimes != List::EMPTY
            || matches!(types.get(subject), Shape::Opaque(..) | Shape::Object(..))
        {
            return Ok(None);
        }
        let application = Application {
            definition: types.declaring_trait(member),
            subject,
            lifetimes,
            arguments,
        };
        if !self.contains(application)
            || application.has_regions(types)
            || application.contains_projection(types)
            || !checker.closed_trait(application)
        {
            return Ok(None);
        }
        let mut proof = TraitProof::default();
        let Some(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }) = proof.select_ground_implementation(checker, source, application)?
        else {
            return Ok(None);
        };
        checker
            .selected_associated_result_ordered(
                source,
                member,
                (implementation.owner, arguments, lifetimes),
                false,
            )
            .map(Some)
    }
}

impl TraitProof {
    // A ground, closed application (no generic parameters or non-static
    // regions, e.g. `u64: KnownLayout`) prefers a global implementation over a
    // shadowing where-clause premise so its associated types still normalize.
    pub(super) fn select_ground_implementation(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        key: Application,
    ) -> Result<Option<Evidence>> {
        let types = &checker.typed.types;
        if matches!(
            types.get(key.subject),
            Shape::Opaque(..) | Shape::Object(..)
        ) || key.has_regions(types)
            || key.contains_projection(types)
            || !checker.closed_trait(key)
        {
            return Ok(None);
        }
        let mut terms = Terms::default();
        let goal = Goal::from_application(types, key);
        let root = goal.subject;
        let heads = Head::proof_heads(types, &mut terms, root);
        let empty = Assumptions::default();
        let requirements = self.requirements.len();
        let equalities = self.equalities.len();
        let witness = (self.next_witness, self.witness_mode);
        let condition = self.checkpoint_conditions();
        let found = self.select_without_assumption(
            checker,
            source,
            &mut terms,
            &empty,
            (&goal, Some(key)),
            (root, heads, None),
        )?;
        if let Outcome::Proven(evidence @ Evidence::Implemented { .. }) = found {
            return Ok(Some(evidence));
        }
        self.requirements.truncate(requirements);
        self.equalities.truncate(equalities);
        self.restore_witnesses(witness.0);
        self.witness_mode = witness.1;
        self.finish_condition_candidate(condition, false)?;
        Ok(None)
    }

    pub(super) fn select_proven_result_bound(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (terms, assumptions): (&mut Terms, &Assumptions),
        subject: TypeId,
        (goal, key): (&Goal, Option<Application>),
    ) -> Result<Option<Evidence>> {
        self.with_proven_result(
            checker,
            source,
            (terms, assumptions),
            subject,
            |solver, checker, terms, facts| {
                let mut selected = None;
                for &premise in facts.matching(goal.definition) {
                    if let Some(outcome) = solver.consider(
                        (checker, source, terms),
                        facts,
                        goal,
                        Candidate::Assumption(premise),
                        &mut selected,
                    )? {
                        return Ok(match outcome {
                            Outcome::Proven(evidence) => Some(evidence),
                            _ => None,
                        });
                    }
                }
                if let Some(premise) = selected
                    && let Outcome::Proven(evidence) = solver.try_candidate(
                        (checker, source, terms),
                        facts,
                        goal,
                        premise,
                        true,
                    )?
                {
                    return Ok(Some(evidence));
                }
                solver
                    .match_quantified_assumptions(checker, source, terms, facts, goal, key)
                    .map(|application| application.map(Evidence::Assumed))
            },
        )
    }

    pub(super) fn with_proven_result<T>(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (terms, assumptions): (&mut Terms, &Assumptions),
        projection: TypeId,
        apply: impl FnOnce(&mut Self, &mut Checker<'_>, &mut Terms, &Assumptions) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        let Shape::Projection(member, subject, ..) = checker.typed.types.get(projection) else {
            return Ok(None);
        };
        let family = checker.family(member).is_some();
        if !family {
            // A projected receiver's parent application can follow from
            // that receiver's own result contract, outside the premises.
            // A parent application with lifetimes or projections can also
            // match an assumption whose spelling differs from the receiver's.
            let (_, parent) = checker.projection_goal(projection);
            let provable_parent = matches!(checker.typed.types.get(subject), Shape::Projection(..))
                || (parent.has_regions(&checker.typed.types)
                    || parent.contains_projection(&checker.typed.types))
                    && assumptions.has_trait(parent.definition);
            if !provable_parent
                || assumptions.contains(parent)
                || checker.is_discriminant_application(parent)
                || checker.is_pointee_application(parent)
            {
                return Ok(None);
            }
        }
        if checker.header_readiness.is_some() {
            checker.require_written_result_contract(member)?;
        }
        let results = checker.typed.traits.results()?;
        if results.written_contract(member).is_empty()
            && (family || results.proof_where_contract(member).next().is_none())
        {
            return Ok(None);
        }
        let mark = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let requirements = self.requirements.len();
        let equalities = self.equalities.len();
        let aliases = self.alias_equalities;
        let witnesses = self.next_witness;
        let receiver = self.constant_receiver;
        let opaque = self.evidence.opaque_assumption;
        let condition_mark = self.checkpoint_conditions();
        let result = self.proven_result_facts(checker, source, (terms, assumptions), projection);
        self.constant_receiver = receiver;
        self.evidence.opaque_assumption = opaque;
        let result = match result {
            Ok(Some(facts)) => apply(self, checker, terms, &facts),
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        };
        let retain = matches!(result, Ok(Some(_)));
        terms.resolve_checkpoint(mark, retain);
        if !retain {
            self.requirements.truncate(requirements);
            self.equalities.truncate(equalities);
            self.alias_equalities = aliases;
            self.restore_witnesses(witnesses);
            self.constant_receiver = receiver;
            self.evidence.opaque_assumption = opaque;
            if revision == checker.type_publication_revision() {
                checker.typed.types.rewind(types);
            }
        }
        self.finish_condition_candidate(condition_mark, retain)?;
        result
    }

    fn proven_result_facts(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (terms, assumptions): (&mut Terms, &Assumptions),
        projection: TypeId,
    ) -> Result<Option<Assumptions>> {
        checker.spend_trait_work(source)?;
        let (member, application) = checker.projection_goal(projection);
        let goal = Goal::from_application(&checker.typed.types, application);
        if self.check_premise(checker, source, terms, assumptions, &goal)? != Some(true) {
            return Ok(None);
        }
        if checker.family(member).is_none() {
            return Assumptions::member_result_facts(checker, source, member, application);
        }
        if !self.check_family_inputs(checker, source, (terms, assumptions), projection)? {
            return Ok(None);
        }
        let mut predicates = Vec::new();
        checker.family_result_predicates(source, projection, &mut predicates)?;
        let mut facts = Assumptions::default();
        facts.extend_predicates(checker, source, &predicates)?;
        // The caller keeps any pending regions from the application proof.
        // The result promises stay local to this demand, outside its premises.
        Ok(Some(facts))
    }

    pub(super) fn check_family_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (terms, assumptions): (&mut Terms, &Assumptions),
        projection: TypeId,
    ) -> Result<bool> {
        let mut prerequisites = Vec::new();
        checker.family_application_requirements(source, projection, &mut prerequisites)?;
        self.check_result_conditions(checker, source, terms, assumptions, prerequisites)
    }

    pub(super) fn check_result_conditions(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        prerequisites: Vec<Predicate>,
    ) -> Result<bool> {
        let mut substitution = regions::substitute::Substituter::default();
        for predicate in prerequisites {
            let status = if let Predicate::ForAll(id) = predicate {
                let clause = checker.typed.quantified(id);
                self.check_applied_quantified(
                    checker,
                    source,
                    terms,
                    assumptions,
                    clause,
                    &mut substitution,
                )?
            } else {
                self.check_opened_condition(checker, source, terms, assumptions, predicate)?
            };
            if !matches!(status, Conditions::Complete) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
