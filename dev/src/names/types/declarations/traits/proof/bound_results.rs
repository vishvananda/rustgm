use super::{
    Application, Assumptions, Checker, Conditions, DefId, Evidence, Goal, HashMap, NonZeroU32,
    Outcome, Predicate, Region, Result, Shape, Site, Terms, TraitProof, TypeId, WitnessMode,
    regions,
};
use std::cell::RefCell;

pub(in crate::names::types) enum SignatureProjection {
    Presumed,
    Normalized(TypeId),
}

impl TraitProof {
    pub(in crate::names::types) fn prove_signature_projection(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (member, application): (DefId, Application),
        (first, depth, instantiated): (NonZeroU32, u32, bool),
    ) -> Result<Option<SignatureProjection>> {
        if instantiated && !application.has_concrete_inputs(&checker.typed.types) {
            return Ok(None);
        }
        terms.reset();
        self.requirements.clear();
        self.equalities.clear();
        self.alias_equalities = 0;
        self.next_witness = Some(first);
        self.witness_mode = WitnessMode::Fresh;
        self.start_quantified_witnesses(depth);
        let goal = Goal::from_application(&checker.typed.types, application);
        if !instantiated {
            return self
                .match_quantified_assumptions_with_witnesses(
                    checker,
                    source,
                    terms,
                    assumptions,
                    &goal,
                    (Some(application), true),
                )
                .map(|selected| selected.map(|_| SignatureProjection::Presumed));
        }
        let Outcome::Proven(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }) = self.select(checker, source, terms, assumptions, &goal)?
        else {
            return Ok(None);
        };
        checker
            .selected_associated_result(source, member, implementation.owner, arguments, lifetimes)
            .map(|result| Some(SignatureProjection::Normalized(result)))
    }

    pub(super) fn normalize_bound_result(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        projection: TypeId,
        signature: Option<(&Assumptions, u32)>,
    ) -> Result<Option<TypeId>> {
        let (member, application) = checker.projection_goal(projection);
        let assumptions = if application.has_concrete_inputs(&checker.typed.types) {
            Assumptions::default()
        } else if let Some((header, nesting)) = signature {
            header.under_signature_binders(&mut checker.typed, nesting, application)
        } else {
            return Ok(None);
        };
        let family = checker.family(member).is_some();
        let goal = Goal::from_application(&checker.typed.types, application);
        let mut terms = Terms::default();
        let requirements = self.requirements.len();
        let equalities = self.equalities.len();
        let witnesses = self.next_witness.take();
        let mode = std::mem::replace(&mut self.witness_mode, WitnessMode::Matched);
        let aliases = self.alias_equalities;
        let constant = self.constant_request.take();
        let receiver = self.constant_receiver;
        let opaque = self.evidence.opaque_assumption;
        let selection = self
            .select(checker, source, &mut terms, &assumptions, &goal)
            .and_then(|outcome| {
                if matches!(outcome, Outcome::Proven(Evidence::Implemented { .. }))
                    && (!family
                        || self.check_bound_family_inputs(
                            checker,
                            source,
                            (&mut terms, &assumptions),
                            projection,
                        )?)
                    && self.bound_requirements_hold(
                        checker,
                        source,
                        requirements,
                        equalities,
                        signature.map(|_| application.subject),
                    )?
                {
                    Ok(Some(outcome))
                } else {
                    Ok(None)
                }
            });
        // Local binder coordinates are left in the selected template. Only
        // proofs that work for arbitrary local slots can leave this scope.
        self.requirements.truncate(requirements);
        self.equalities.truncate(equalities);
        self.next_witness = witnesses;
        self.witness_mode = mode;
        self.alias_equalities = aliases;
        self.constant_request = constant;
        self.constant_receiver = receiver;
        self.evidence.opaque_assumption = opaque;
        let Some(Outcome::Proven(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        })) = selection?
        else {
            return Ok(None);
        };
        if signature.is_some()
            && !checker.closed_trait(application)
            && !checker.final_associated_type(member, implementation.owner)
        {
            // A concrete caller may select a more specialized result.
            return Ok(None);
        }
        if family {
            let Shape::Projection(_, _, _, inputs) = checker.typed.types.get(projection) else {
                unreachable!()
            };
            checker
                .instantiate_selected_family(
                    source,
                    member,
                    (implementation.owner, arguments, lifetimes),
                    inputs,
                )
                .map(Some)
        } else {
            checker
                .selected_associated_result(
                    source,
                    member,
                    implementation.owner,
                    arguments,
                    lifetimes,
                )
                .map(Some)
        }
    }

    fn check_bound_family_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (terms, assumptions): (&mut Terms, &Assumptions),
        projection: TypeId,
    ) -> Result<bool> {
        let mut prerequisites = Vec::new();
        checker.family_application_requirements(source, projection, &mut prerequisites)?;
        for predicate in prerequisites {
            let holds = if matches!(predicate, Predicate::ForAll(_)) {
                Self::prove_bound_family_requirement(checker, source, predicate)?
            } else {
                matches!(
                    self.check_opened_condition(checker, source, terms, assumptions, predicate,)?,
                    Conditions::Complete
                )
            };
            if !holds {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(in crate::names::types::declarations::traits) fn prove_bound_family_requirement(
        checker: &mut Checker<'_>,
        source: Site,
        predicate: Predicate,
    ) -> Result<bool> {
        let checkpoint = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let assumptions = Assumptions::default();
        let holds = if let Predicate::ForAll(id) = predicate {
            let clause = checker.typed.quantified(id);
            Self::prove_bound_quantifier(checker, source, &assumptions, clause)
        } else {
            let mut proof = TraitProof::default();
            proof
                .check_opened_condition(
                    checker,
                    source,
                    &mut Terms::default(),
                    &assumptions,
                    predicate,
                )
                .and_then(|condition| {
                    if matches!(condition, Conditions::Complete) {
                        proof.bound_requirements_hold(checker, source, 0, 0, None)
                    } else {
                        Ok(false)
                    }
                })
        };
        if revision == checker.type_publication_revision() {
            checker.typed.types.rewind(checkpoint);
        }
        holds
    }

    fn prove_bound_quantifier(
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        mut clause: regions::quantified::Clause,
    ) -> Result<bool> {
        let mut proof = regions::Proof::default();
        proof.start(0, 0, &[]);
        let mut slots = HashMap::default();
        let mut substitute = regions::substitute::Substituter::default();
        let identities = RefCell::new((&mut slots, &mut proof));
        // Treat free lifetimes as independent universals in this proof.
        // The clause keeps its own binder until the trait solver opens it.
        clause.predicate = regions::quantified::rewrite(
            &mut checker.typed.types,
            &mut substitute,
            clause.predicate,
            &|region, inner| {
                let key = match region {
                    Region::Static | Region::Erased => return region,
                    Region::Bound { depth, .. } if depth <= inner => return region,
                    Region::Bound { depth, index } => Region::Bound {
                        depth: depth - inner - 1,
                        index,
                    },
                    Region::Pending(_) => region,
                };
                let (slots, proof) = &mut *identities.borrow_mut();
                *slots
                    .entry(key)
                    .or_insert_with(|| proof.open_projection_binder())
            },
        );
        let mut traits = TraitProof::default();
        if !traits.prove_quantified_requirement(
            checker,
            source,
            &mut Terms::default(),
            assumptions,
            clause,
            &mut proof,
        )? || !proof.unconditional_capabilities_hold(&checker.typed.types)
        {
            return Ok(false);
        }
        let mut implied = Vec::new();
        proof.implied_outlives(checker.graph, source, 0, &mut implied)?;
        Ok(implied.into_iter().all(|holds| holds))
    }

    pub(super) fn bound_requirements_hold(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        requirements: usize,
        equalities: usize,
        subject: Option<TypeId>,
    ) -> Result<bool> {
        if self.trivial_region_requirements(requirements, equalities) {
            return Ok(true);
        }
        if self.equalities[equalities..]
            .iter()
            .any(|&(left, right)| left != right)
        {
            return Ok(false);
        }
        let checkpoint = checker.typed.types.checkpoint();
        let proven = Self::prove_bound_requirements(
            checker,
            source,
            &self.requirements[requirements..],
            subject,
        );
        checker.typed.types.rewind(checkpoint);
        proven
    }

    fn prove_bound_requirements(
        checker: &mut Checker<'_>,
        source: Site,
        requirements: &[Predicate],
        subject: Option<TypeId>,
    ) -> Result<bool> {
        let mut proof = regions::Proof::default();
        proof.start(0, 0, &[]);
        let mut slots = HashMap::default();
        let mut substitute = regions::substitute::Substituter::default();
        let identities = RefCell::new((&mut slots, &mut proof));
        let open = |region, inner| {
            let key = match region {
                Region::Static | Region::Erased => return region,
                Region::Bound { depth, .. } if depth < inner => return region,
                Region::Bound { depth, index } => Region::Bound {
                    depth: depth - inner,
                    index,
                },
                Region::Pending(_) => region,
            };
            let (slots, proof) = &mut *identities.borrow_mut();
            *slots
                .entry(key)
                .or_insert_with(|| proof.open_projection_binder())
        };
        if let Some(ty) = subject {
            // The written projection also requires its subject to be well
            // formed. Open it in the same scope as the impl prerequisites.
            let ty = substitute.rewrite(&mut checker.typed.types, ty, 0, &open);
            identities
                .borrow_mut()
                .1
                .well_formed(&checker.typed, ty, true, source);
        }
        for &predicate in requirements {
            match predicate {
                Predicate::Capability(ty, cap, _) => {
                    if !cap.holds(&checker.typed.types, ty) {
                        return Ok(false);
                    }
                }
                Predicate::Region(..) | Predicate::Type(..) | Predicate::WellFormed(_) => {
                    let predicate = regions::quantified::rewrite(
                        &mut checker.typed.types,
                        &mut substitute,
                        predicate,
                        &open,
                    );
                    identities
                        .borrow_mut()
                        .1
                        .predicate(&checker.typed, predicate, false, source);
                }
                _ => return Ok(false),
            }
        }
        let mut implied = Vec::new();
        proof.implied_outlives(checker.graph, source, 0, &mut implied)?;
        Ok(implied.into_iter().all(|holds| holds))
    }
}
