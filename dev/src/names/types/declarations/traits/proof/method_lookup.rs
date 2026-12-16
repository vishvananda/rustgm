use super::{
    Argument, Assumptions, Checker, ConditionSite, Conditions, DefId, Failure, Goal, GoalOrigin,
    InherentMatch, InherentScope, NonZeroU32, Outcome, Predicate, Region, Relation, Result, Shape,
    Site, Substitute, Term, Terms, TraitProof, UNSATISFIED, WitnessMode, fresh_arguments, regions,
};

impl TraitProof {
    pub(in crate::names::types) fn probe_method(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        definition: DefId,
        (subject, autoref): (Term, Option<bool>),
        witness_base: Option<NonZeroU32>,
    ) -> Result<bool> {
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        self.next_witness = witness_base;
        self.witness_mode = WitnessMode::Matched;
        self.start_quantified_witnesses(0);
        let identity = checker.typed.traits.identities[&definition];
        let count = checker
            .typed
            .types
            .region_lists
            .get(identity.lifetimes)
            .len();
        // Lookup tests shape. The selected callable gets its own inference
        // regions and must prove the full equations in the caller's context.
        let lifetimes = checker
            .typed
            .types
            .region_lists
            .intern(&vec![Region::Static; count]);
        let subject = if let Some(mutable) = autoref {
            terms.structure(
                &mut checker.typed.types,
                Shape::Reference(mutable, Region::Static, subject),
                &[],
            )
        } else {
            subject
        };
        let mut goal = Goal {
            definition,
            subject,
            lifetimes,
            arguments: fresh_arguments(checker, terms, definition),
            assumption_only: false,
            origin: Some(GoalOrigin::MethodProbe),
        };
        let try_reflexive = goal.arguments.len() == 1
            && checker
                .graph
                .comparison
                .as_ref()
                .and_then(|header| header.trait_kind(definition))
                .is_some()
            && matches!(
                terms.shape(&checker.typed.types, terms.find_root(subject)),
                Some(
                    Shape::Reference(..)
                        | Shape::Array(..)
                        | Shape::DependentArray(..)
                        | Shape::Slice(..)
                )
            );
        let result = if try_reflexive {
            let attempt = terms.checkpoint();
            let result = self.select(checker, source, terms, assumptions, &goal);
            terms.resolve_checkpoint(attempt, false);
            if matches!(result, Ok(Outcome::Missing)) {
                self.restore_witnesses(witness_base);
                goal.arguments[0] = Argument::Type(subject);
                self.requirements.clear();
                self.equalities.clear();
                self.select(checker, source, terms, assumptions, &goal)
            } else {
                result
            }
        } else {
            self.select(checker, source, terms, assumptions, &goal)
        };
        // Quantified premises can establish a receiver shape during lookup.
        // Only the selected call may publish their region obligations.
        self.restore_witnesses(None);
        terms.resolve_checkpoint(checkpoint, false);
        if revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        self.requirements.clear();
        self.equalities.clear();
        result.map(|outcome| !matches!(outcome, Outcome::Missing))
    }

    pub(in crate::names::types) fn probe_inherent_candidate(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        owner: DefId,
        actual: Term,
        mut scope: Option<InherentScope<'_>>,
    ) -> Result<InherentMatch> {
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        self.requirements.clear();
        self.equalities.clear();
        let mut published = false;
        if let Some(scope) = &scope {
            self.next_witness = Some(scope.base);
            self.witness_mode = WitnessMode::Matched;
            self.start_quantified_witnesses(0);
        }
        let result = (|| {
            let mut arguments = fresh_arguments(checker, terms, owner);
            let mut target = checker.typed.definitions[owner.index()].unwrap();
            let mut lifetimes = Vec::new();
            if scope.is_some() {
                let arity = checker
                    .typed
                    .contracts
                    .arities
                    .get(&owner)
                    .copied()
                    .unwrap_or(0);
                if arity != 0 {
                    for _ in 0..arity {
                        lifetimes.push(self.witness_region(checker, source)?);
                    }
                    let env = regions::substitute::Substitution {
                        arguments: &lifetimes,
                        captures: &[],
                        remove_binder: true,
                    };
                    target = regions::substitute::Substituter::default().apply(
                        &mut checker.typed.types,
                        target,
                        0,
                        &env,
                    );
                }
            }
            let mut projections = Vec::new();
            let generics = &checker.generics;
            let mut substitute = Substitute::new(
                &mut checker.typed.types,
                terms,
                checker.graph,
                source,
                |def| generics.argument(owner, &arguments, def),
            );
            if substitute.types().contains_projection(target) {
                // Match the nominal's other arguments before checking the
                // result equations. The result cannot determine its inputs.
                substitute = substitute.collect_projections(&mut projections);
            }
            let expected = substitute.apply(target)?;
            match terms.relate(
                &checker.typed.types,
                expected,
                actual,
                if lifetimes.is_empty() {
                    Relation::Equal
                } else {
                    Relation::TraitEqual
                },
                true,
            ) {
                Ok(()) => {}
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(_) => return Ok(InherentMatch::Incompatible),
            }
            if !lifetimes.is_empty() {
                self.equalities.extend_from_slice(&terms.region_pairs);
            }
            let condition_site = scope
                .as_mut()
                .and_then(|scope| {
                    scope
                        .callable
                        .as_deref_mut()
                        .map(|callable| ConditionSite::InherentReceiver {
                            proof: scope.proof,
                            callable,
                            published: &mut published,
                        })
                })
                .unwrap_or(ConditionSite::Other);
            match self.check_conditions(
                checker,
                source,
                terms,
                assumptions,
                (owner, condition_site),
                &lifetimes,
                &mut arguments,
            )? {
                Conditions::RegionMismatch => return Ok(InherentMatch::RegionMismatch),
                Conditions::RejectedClosure { .. } => return Ok(InherentMatch::Unsatisfied(None)),
                Conditions::Rejected(capability) => {
                    return Ok(InherentMatch::Unsatisfied(
                        capability.filter(|_| projections.is_empty()),
                    ));
                }
                _ => {}
            }
            if let Some(scope) = scope.as_mut()
                && self.opened_witnesses(scope.base)
                && !self.inherent_scope_satisfiable(
                    checker,
                    source,
                    assumptions,
                    scope.proof,
                    (scope.base, scope.aliases),
                )?
            {
                return Ok(InherentMatch::RegionMismatch);
            }
            self.match_inherent_projections(checker, source, terms, assumptions, projections)
                .map(|matched| {
                    if matched {
                        InherentMatch::Applicable
                    } else {
                        InherentMatch::Unsatisfied(None)
                    }
                })
        })();
        terms.resolve_checkpoint(checkpoint, false);
        if revision == checker.type_publication_revision() && (!published || result.is_err()) {
            if let Some(scope) = &mut scope
                && types.has_new_shapes(&checker.typed.types)
            {
                scope.proof.forget_type_summaries();
            }
            checker.typed.types.rewind(types);
        }
        self.requirements.clear();
        self.equalities.clear();
        result
    }

    fn inherent_scope_satisfiable(
        &self,
        checker: &Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        proof: &mut regions::Proof,
        (base, aliases): (NonZeroU32, &[Region]),
    ) -> Result<bool> {
        if self.requirements.is_empty()
            && self.equalities.iter().all(|&(left, right)| left == right)
        {
            return Ok(true);
        }
        proof.start_candidate_scope(base, aliases);
        self.register_region_witnesses(proof, source)?;
        for &(left, right) in &self.equalities {
            proof.predicate(
                &checker.typed,
                Predicate::Region(left, right),
                false,
                source,
            );
            proof.predicate(
                &checker.typed,
                Predicate::Region(right, left),
                false,
                source,
            );
        }
        for &predicate in &self.requirements {
            proof.predicate(&checker.typed, predicate, false, source);
        }
        for &(site, predicate) in &assumptions.implied {
            if matches!(
                predicate,
                Predicate::Region(..) | Predicate::Type(..) | Predicate::ForAll(_)
            ) {
                proof.predicate(&checker.typed, predicate, true, site);
            }
        }
        proof.outlives_satisfiable(checker.graph, source)
    }

    pub(super) fn callable_lookup_regions_satisfiable(
        &self,
        checker: &Checker<'_>,
        source: Site,
        proof: &mut regions::Proof,
        (base, first): (NonZeroU32, usize),
    ) -> Result<bool> {
        let pairs = self.equalities[first..]
            .iter()
            .copied()
            .filter(|&(left, right)| {
                left != right
                    && [left, right]
                        .into_iter()
                        .all(|region| !matches!(region, Region::Bound { .. } | Region::Erased))
            })
            .peekable();
        let mut pairs = pairs;
        if pairs.peek().is_none() {
            return Ok(true);
        }
        // This check can reject a contradiction inside the opened equation.
        // The selected candidate still checks the full caller environment.
        proof.start_candidate_scope(base, &[]);
        self.register_region_witnesses(proof, source)?;
        for (left, right) in pairs {
            proof.predicate(
                &checker.typed,
                Predicate::Region(left, right),
                false,
                source,
            );
            proof.predicate(
                &checker.typed,
                Predicate::Region(right, left),
                false,
                source,
            );
        }
        proof.outlives_satisfiable(checker.graph, source)
    }

    pub(in crate::names::types) fn prove_inherent_member(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        owner: DefId,
        lifetimes: &[Region],
        arguments: &[Argument],
        witness_base: NonZeroU32,
    ) -> Result<()> {
        self.requirements.clear();
        self.equalities.clear();
        self.next_witness = checker.inspect_traits.then_some(witness_base);
        self.witness_mode = WitnessMode::Fresh;
        let site = if checker.inspect_traits {
            ConditionSite::InherentConstant
        } else {
            ConditionSite::Other
        };
        let mut arguments = arguments.to_vec();
        match self.check_conditions(
            checker,
            source,
            terms,
            assumptions,
            (owner, site),
            lifetimes,
            &mut arguments,
        )? {
            Conditions::Complete => Ok(()),
            Conditions::Rejected(Some(failure)) => Err(checker.error(source, failure.diagnostic())),
            Conditions::Pending
            | Conditions::Rejected(None)
            | Conditions::RejectedClosure { .. }
            | Conditions::RegionMismatch => Err(checker.error(source, UNSATISFIED)),
        }
    }
}
