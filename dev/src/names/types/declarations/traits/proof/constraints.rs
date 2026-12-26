use super::super::generics::NominalApplications;
use super::super::projections::{EquationOrigin, ResultEquations};
use super::quantified::{DispatchEquation, EquationMatchWork, SignatureEquationProof};
use super::{
    Application, Argument, Assumptions, Checker, Conditions, DefId, DeferredProjection, Evidence,
    Failure, Goal, GoalOrigin, HashMap, HashSet, List, Missing, NonZeroU32, Outcome, Predicate,
    Region, Relation, Result, Shape, Site, Term, Terms, TraitProof, TypeId, TypedCrate, Types,
    WitnessMode, projections, regions, retain_condition_shape,
};
use crate::names::types::FactResult;
use crate::names::types::declarations::generics::substitute::{LexicalScopes, Scratch, Substitute};
use crate::names::types::{store::TypeCheckpoint, terms::Checkpoint};
use std::cell::Cell;

#[derive(Default)]
pub(in crate::names::types::declarations) struct SignatureEquations {
    assumptions: Assumptions,
    proof: Option<SignatureEquationProof>,
    matching: EquationMatchWork,
    results: HashMap<TypeId, (TypeId, std::ops::Range<usize>)>,
}

impl SignatureEquations {
    pub(in crate::names::types::declarations::traits) fn normalize(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (owner, projection, binders): (DefId, TypeId, u32),
        predicates: &[(Site, Predicate)],
    ) -> Result<TypeId> {
        if self.proof.is_none() {
            self.assumptions
                .extend_predicates(checker, source, predicates)?;
            self.proof = Some(SignatureEquationProof::new(binders));
        }
        let proof = self.proof.as_mut().ok_or(Missing("proof state"))?;
        if let Some(&(result, ref comparison)) = self.results.get(&projection) {
            if !comparison.is_empty() {
                // The structural result is shared. Each written occurrence
                // still owns a fresh comparison under the same predicates.
                proof.replay_comparison(checker, source, comparison.clone())?;
            }
            return Ok(result);
        }
        let start = proof.save_comparison();
        let selected = self
            .assumptions
            .quantified
            .as_ref()
            .map(|premises| {
                premises.equation(
                    checker,
                    source,
                    (projection, &self.assumptions),
                    (0, Some(proof), None),
                    &mut self.matching,
                    None,
                )
            })
            .transpose()?
            .flatten();
        let comparison = proof.finish_comparison(start, selected.is_some())?;
        let result = selected.unwrap_or(projection);
        if proof.uses_captures {
            checker.record_quantified_signature_captures(owner, proof.empty_capture)?;
        }
        self.results.insert(projection, (result, comparison));
        Ok(result)
    }
}

#[derive(Clone, Copy)]
pub(in crate::names::types) enum ProjectionEqualityScope {
    Declaration { depth: u32, preserve_witness: bool },
    CallableQuantified,
    CallableResultContract,
}

impl Assumptions {
    pub(super) fn opaque_projection_equation(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        projection: TypeId,
        subject: TypeId,
        nesting: u32,
    ) -> Result<Option<TypeId>> {
        let Some(facts) = self.opaque_result_facts(checker, source, subject)? else {
            return Ok(None);
        };
        facts.equation_in_scope(
            checker,
            source,
            projection,
            (nesting, None),
            &mut EquationMatchWork::default(),
        )
    }

    pub(in crate::names::types::declarations::traits) fn object_projection_equation(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        projection: TypeId,
        application: Application,
        nesting: u32,
    ) -> Result<Option<TypeId>> {
        let Some(facts) =
            self.object_result_facts(checker, application.subject, application.definition)
        else {
            return Ok(None);
        };
        facts.equation_in_scope(
            checker,
            source,
            projection,
            (nesting, None),
            &mut EquationMatchWork::default(),
        )
    }

    pub(in crate::names::types) fn call_bound_output(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        application: Application,
        nesting: u32,
        work: &mut EquationMatchWork,
    ) -> Result<TypeId> {
        let output = if checker
            .graph
            .source_async_call_kind(application.definition)
            .is_some()
        {
            checker
                .graph
                .role(crate::names::source_bindings::Role::AsyncFnOnceOutput)
        } else {
            checker.graph.callable_output_member()
        }
        .ok_or(Missing("callable output member"))?;
        let types = &mut checker.typed.types;
        let mut subject = application.subject;
        if nesting != 0 && types.has_regions(subject) {
            // Receiver lookup uses the body's subject. The callable's
            // result projection sits under the quantified input binder.
            work.substitute.reset();
            subject = work
                .substitute
                .rewrite(types, subject, 0, &|region, inner| match region {
                    Region::Bound { depth, .. } if depth >= inner => {
                        regions::substitute::shift(region, nesting)
                    }
                    _ => region,
                });
        }
        let projection = types.intern(Shape::Projection(
            output,
            subject,
            List::EMPTY,
            application.arguments,
        ));
        self.equation_in_scope(checker, source, projection, (nesting, None), work)
            .map(|result| result.unwrap_or(projection))
    }

    pub(in crate::names::types::declarations) fn track_equation_conflicts(&mut self) {
        self.conflicting_equations.ensure();
    }

    pub(in crate::names::types::declarations) fn check_equation_conflicts(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
    ) -> Result<()> {
        let Some(conflicts) = self
            .conflicting_equations
            .get()
            .filter(|set| set.iter().any(|&(_, _, inherited)| inherited))
        else {
            return Ok(());
        };
        let mut results: Vec<_> = conflicts.iter().map(|&(_, right, _)| right).collect();
        self.normalize_equations(checker, source, &mut results, 0)?;
        let types = &checker.typed.types;
        let mut rigid = HashMap::default();
        for (&(left, _, inherited), result) in conflicts.iter().zip(results) {
            // A symbolic result or a result depending on region equality can
            // agree with a different spelling under the owner's premises.
            if types.has_parameters(result)
                || types.contains_projection(result)
                || types.has_regions(result)
            {
                continue;
            }
            let (first, different) = rigid.entry(left).or_insert((result, false));
            *different |= *first != result;
            if inherited && *different {
                return Err(checker.error(
                    source,
                    "conflicting associated type equalities for the same projection",
                ));
            }
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn equation_result(
        &self,
        types: &Types,
        projection: TypeId,
    ) -> Option<TypeId> {
        let ordinary = self
            .equations
            .as_ref()
            .and_then(|equations| equations.map.get(&projection));
        let result = self
            .result_contracts
            .as_ref()
            .and_then(|contracts| contracts.argument_equations.as_ref())
            .and_then(|equations| {
                let Shape::Projection(member, subject, List::EMPTY, List::EMPTY) =
                    types.get(projection)
                else {
                    return None;
                };
                equations.get(&(member, subject))
            });
        match (ordinary, result) {
            (Some(left), Some(right)) if left != right => None,
            _ => ordinary.or(result).copied().flatten(),
        }
    }

    pub(in crate::names::types) fn has_equations(&self) -> bool {
        self.has_ordinary_equations() || self.has_quantified_equations()
    }

    fn has_ordinary_equations(&self) -> bool {
        self.equations
            .as_ref()
            .is_some_and(|equations| !equations.map.is_empty())
            || self
                .result_contracts
                .as_ref()
                .and_then(|contracts| contracts.argument_equations.as_ref())
                .is_some_and(|equations| !equations.is_empty())
    }

    pub(in crate::names::types::declarations::traits) fn exact_equation(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        projection: TypeId,
        work: &mut EquationMatchWork,
    ) -> Result<Option<TypeId>> {
        self.equation_in_scope(checker, source, projection, (0, None), work)
    }

    pub(in crate::names::types) fn normalize_equations(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        roots: &mut [TypeId],
        nesting: u32,
    ) -> Result<()> {
        if !self.has_equations()
            && (self.seen.is_empty()
                || !roots
                    .iter()
                    .any(|&ty| checker.typed.types.contains_projection(ty)))
        {
            return Ok(());
        }
        let mut work = ConstraintTypes::default();
        work.normalize_roots(
            checker,
            source,
            roots,
            NormalizationScope {
                nesting,
                equations: self.has_equations().then_some(self),
                ..Default::default()
            },
            &mut |checker, projection, (_, depth), _| {
                self.resolve_ground_assumed_projection(checker, source, projection, depth)
            },
        )
    }

    pub(in crate::names::types::declarations::traits) fn normalize_application_equations(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        application: Application,
    ) -> Result<Application> {
        application.normalize_type_inputs(checker, |checker, roots| {
            self.normalize_equations(checker, source, roots, 0)
        })
    }

    fn equation_in_scope(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        projection: TypeId,
        (nesting, signature): (u32, Option<&mut SignatureEquationProof>),
        work: &mut EquationMatchWork,
    ) -> Result<Option<TypeId>> {
        if let Some(premises) = &self.quantified
            && let Some(result) = premises.equation(
                checker,
                source,
                (projection, self),
                (nesting, signature, None),
                work,
                None,
            )?
        {
            return Ok(Some(result));
        }
        Ok(self.ordinary_equation(checker, projection, nesting))
    }

    pub(super) fn normalized_quantified_arguments(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        projection: TypeId,
    ) -> Result<Option<List>> {
        let (_, pattern) = checker.projection_goal(projection);
        if pattern.arguments == List::EMPTY || !self.has_ordinary_equations() {
            return Ok(None);
        }
        // The quantified premise fixes its receiver. Rewrite only its
        // arguments, one binder down. Consulting quantified equations
        // here could reenter the very match that requested this rewrite.
        let normalized = pattern.normalize_type_inputs(checker, |checker, roots| {
            if roots.len() == 1 {
                return Ok(());
            }
            let scope = NormalizationScope {
                nesting: 1,
                ..Default::default()
            };
            ConstraintTypes::default().normalize_roots(
                checker,
                source,
                &mut roots[1..],
                scope,
                &mut |cx, left, (_, depth), _| Ok(self.ordinary_equation(cx, left, depth)),
            )
        })?;
        Ok((normalized.arguments != pattern.arguments).then_some(normalized.arguments))
    }

    fn ordinary_equation(
        &self,
        checker: &mut Checker<'_>,
        projection: TypeId,
        nesting: u32,
    ) -> Option<TypeId> {
        if nesting == 0 {
            return self.equation_result(&checker.typed.types, projection);
        }
        let (member, goal) = checker.projection_goal(projection);
        let family = checker.family(member).is_some();
        let mut substitute = regions::substitute::Substituter::default();
        let types = &mut checker.typed.types;
        let rebased = if family {
            let Some(Predicate::ProjectionEq(rebased, _)) =
                super::super::super::generics::rebase_callable_requirement(
                    types,
                    &mut substitute,
                    Predicate::ProjectionEq(projection, projection),
                    nesting,
                )
            else {
                return None;
            };
            rebased
        } else if types.has_regions(projection) {
            let goal = super::super::super::generics::rebase_callable_goal(
                types,
                &mut substitute,
                goal,
                nesting,
            )?;
            types.intern(goal.projection(member))
        } else {
            projection
        };
        let result = self.equation_result(types, rebased)?;
        substitute.reset();
        Some(
            substitute.rewrite(types, result, 0, &|region, inner| match region {
                Region::Bound { depth, .. } if depth >= inner => {
                    regions::substitute::shift(region, nesting)
                }
                _ => region,
            }),
        )
    }
}

impl Application {
    pub(in crate::names::types::declarations::traits) fn normalize_type_inputs(
        self,
        checker: &mut Checker<'_>,
        normalize: impl FnOnce(&mut Checker<'_>, &mut [TypeId]) -> Result<()>,
    ) -> Result<Self> {
        let types = &checker.typed.types;
        let arguments = types.arguments.get(self.arguments);
        if !arguments
            .iter()
            .any(|arg| matches!(*arg, Argument::Type(ty) if ty.may_contain_projection(types)))
        {
            let mut subject = [self.subject];
            normalize(checker, &mut subject)?;
            return Ok(Self {
                subject: subject[0],
                ..self
            });
        }
        let mut arguments = arguments.to_vec();
        let mut roots = Vec::with_capacity(1 + arguments.len());
        roots.push(self.subject);
        roots.extend(arguments.iter().filter_map(|arg| match *arg {
            Argument::Type(term) => term.concrete(),
            Argument::Const(_) => None,
        }));
        normalize(checker, &mut roots)?;
        let subject = roots[0];
        let mut roots = roots.into_iter().skip(1);
        for argument in &mut arguments {
            if let Argument::Type(term) = argument {
                *term = roots.next().ok_or(Missing("root expression"))?.into();
            }
        }
        let arguments = checker.typed.types.arguments.intern(&arguments);
        Ok(Self {
            subject,
            arguments,
            ..self
        })
    }
}

impl Checker<'_> {
    pub(in crate::names::types::declarations::traits) fn contains_family_projection(
        &self,
        root: TypeId,
    ) -> bool {
        if !self.typed.types.contains_projection(root)
            || self
                .typed
                .traits
                .results
                .as_ref()
                .is_none_or(|results| results.families.is_none())
        {
            return false;
        }
        let mut walk = NominalApplications::default();
        walk.start([root]);
        while let Some((projection, _)) = walk.next_projection(&self.typed.types) {
            if self.family(self.projection_goal(projection).0).is_some() {
                return true;
            }
        }
        false
    }

    pub(in crate::names::types::declarations::traits) fn normalize_owned_signature_results(
        &mut self,
        source: Site,
        owner: DefId,
        roots: &mut [TypeId],
        inherited: bool,
    ) -> Result<()> {
        if !inherited
            && self
                .typed
                .traits
                .results
                .as_ref()
                .is_none_or(|results| results.families.is_none())
            || !roots
                .iter()
                .any(|&ty| self.typed.types.contains_projection(ty))
        {
            return Ok(());
        }
        ConstraintTypes::default().normalize_roots(
            self,
            source,
            roots,
            NormalizationScope::default(),
            &mut |checker, projection, (_, depth), _| {
                if inherited {
                    let (member, goal) = checker.projection_goal(projection);
                    if checker.family(member).is_none()
                        && checker.matches_family_owner(owner, goal, depth)
                    {
                        // A specialized method can use the parent's result
                        // through Self without reselecting the implementation.
                        let result = checker.selected_associated_result(
                            source,
                            member,
                            owner,
                            List::EMPTY,
                            List::EMPTY,
                        )?;
                        let types = &mut checker.typed.types;
                        let result = if depth != 0 && types.has_regions(result) {
                            regions::substitute::Substituter::default().rewrite(
                                types,
                                result,
                                0,
                                &|region, inner| match region {
                                    Region::Bound { depth: binder, .. } if binder >= inner => {
                                        regions::substitute::shift(region, depth)
                                    }
                                    _ => region,
                                },
                            )
                        } else {
                            result
                        };
                        return Ok(Some(result));
                    }
                }
                checker.normalize_owned_family(source, owner, projection, depth)
            },
        )
    }

    pub(in crate::names::types::declarations::traits) fn normalize_owned_family(
        &mut self,
        site: Site,
        owner: DefId,
        projection: TypeId,
        depth: u32,
    ) -> Result<Option<TypeId>> {
        let (member, goal) = self.projection_goal(projection);
        if self.family(member).is_none() || !self.matches_family_owner(owner, goal, depth) {
            return Ok(None);
        }
        let Shape::Projection(_, _, _, inputs) = self.typed.types.get(projection) else {
            unreachable!()
        };
        let family = self.typed.types.arguments.family_arguments(inputs);
        self.instantiate_own_family(site, member, owner, family, (depth, None))
    }

    pub(in crate::names::types::declarations::traits) fn normalize_default_projections(
        &mut self,
        source: Site,
        ty: TypeId,
        owner: Option<DefId>,
        nesting: u32,
    ) -> Result<TypeId> {
        if matches!(self.typed.types.get(ty), Shape::Projection(..)) {
            if let Some(result) = self.closed_projection_result(ty) {
                return Ok(result);
            }
            let (member, goal) = self.projection_goal(ty);
            if self.closed_trait(goal) {
                return self.normalize_closed_projection(
                    source,
                    ty,
                    projections::MISSING_IMPLEMENTATION,
                );
            }
            if !self.typed.types.has_regions(ty) && self.typed.types.generic_inputs(ty).is_empty() {
                let mut arguments = self.typed.types.arguments.get(goal.arguments).to_vec();
                let mut roots = vec![goal.subject];
                roots.extend(arguments.iter().filter_map(|argument| match argument {
                    Argument::Type(ty) => ty.concrete(),
                    Argument::Const(_) => None,
                }));
                self.normalize_closed_result_graph(
                    source,
                    &mut roots,
                    Some(ty),
                    projections::MISSING_IMPLEMENTATION,
                )?;
                let mut roots = roots.into_iter();
                let subject = roots.next().ok_or(Missing("root expression"))?;
                for argument in &mut arguments {
                    if let Argument::Type(ty) = argument {
                        *ty = roots.next().ok_or(Missing("root expression"))?.into();
                    }
                }
                let arguments = self.typed.types.arguments.intern(&arguments);
                let goal = Application {
                    subject,
                    arguments,
                    ..goal
                };
                if self.closed_trait(goal) {
                    return self.normalize_closed_application(
                        source,
                        ty,
                        (member, goal),
                        projections::MISSING_IMPLEMENTATION,
                    );
                }
            }
        }
        let mut select =
            |checker: &mut Checker<'_>, projection, (_, nesting), _: LexicalProjection<'_>| {
                let (_, goal) = checker.projection_goal(projection);
                if checker.closed_trait(goal) {
                    checker
                        .normalize_closed_projection(
                            source,
                            projection,
                            projections::MISSING_IMPLEMENTATION,
                        )
                        .map(Some)
                } else {
                    if let Some(owner) = owner {
                        checker.retain_default_projection(owner, source, projection, nesting)?;
                    }
                    Ok(None)
                }
            };
        let mut roots = [ty];
        ConstraintTypes::default().normalize_roots(
            self,
            source,
            &mut roots,
            NormalizationScope {
                nesting,
                ..NormalizationScope::default()
            },
            &mut select,
        )?;
        Ok(roots[0])
    }

    pub(in crate::names::types::declarations::traits) fn normalize_closed_result_graph(
        &mut self,
        source: Site,
        roots: &mut [TypeId],
        active: Option<TypeId>,
        missing: &'static str,
    ) -> Result<()> {
        self.normalize_closed_result_graph_with(
            source,
            roots,
            active,
            missing,
            &mut PredicateTypeGraph::default(),
        )
    }

    pub(in crate::names::types::declarations::traits) fn normalize_closed_result_graph_with(
        &mut self,
        source: Site,
        roots: &mut [TypeId],
        active: Option<TypeId>,
        missing: &'static str,
        graph: &mut PredicateTypeGraph,
    ) -> Result<()> {
        if !roots
            .iter()
            .any(|&ty| self.typed.types.contains_projection(ty))
        {
            return Ok(());
        }
        graph.clear();
        let work = &mut graph.0;
        work.reject_cycles = true;
        if let Some(active) = active {
            work.active.insert((active, 0));
        }
        work.normalize_roots(
            self,
            source,
            roots,
            NormalizationScope::default(),
            &mut |checker, projection, _, _| {
                if let Some(result) = checker.closed_projection_result(projection) {
                    return Ok(Some(result));
                }
                let (member, goal) = checker.projection_goal(projection);
                if checker.family(member).is_some() {
                    let Shape::Projection(_, _, _, args) = checker.typed.types.get(projection)
                    else {
                        unreachable!()
                    };
                    if !checker.closed_family_application(
                        goal,
                        checker.typed.types.arguments.family_arguments(args),
                    ) {
                        return Ok(None);
                    }
                } else if !checker.closed_trait(goal) {
                    return Ok(None);
                }
                checker
                    .select_closed_projection_result(source, projection, missing)
                    .map(Some)
            },
        )?;
        for ((projection, _), result) in work.completed.drain() {
            if !self.typed.types.contains_projection(result) {
                self.retain_closed_projection_result(projection, result)?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn has_associated_equations(&self) -> bool {
        self.typed
            .traits
            .results
            .as_ref()
            .is_some_and(|results| results.has_equations)
    }

    pub(in crate::names::types::declarations) fn normalize_signature_equations(
        &mut self,
        owner: DefId,
        source: Site,
        signature: Shape<TypeId>,
        facts: &mut [(Site, Term)],
        scoped_facts: &[(usize, u32)],
        projected_self: Option<&mut TypeId>,
    ) -> Result<Shape<TypeId>> {
        if !self.has_associated_equations() {
            return Ok(signature);
        }
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = signature
        else {
            unreachable!()
        };
        let types = &self.typed.types;
        let inputs = types.lists.get(parameters);
        if projected_self.is_none()
            && !types.contains_projection(result)
            && !inputs.iter().any(|&ty| types.contains_projection(ty))
        {
            return Ok(signature);
        }
        let mut roots = inputs.to_vec();
        let arity = roots.len();
        roots.push(result);
        // An impl's Self may include a default argument defined by an
        // associated type. Compare receiver and Self after normalizing
        // both under this method's equations, with the same binder depth.
        if let Some(&target) = projected_self.as_deref() {
            roots.push(target);
        }
        let scoped = roots.iter().any(|&ty| types.has_regions(ty));
        let mut assumptions = Assumptions::default();
        assumptions.extend(self, owner, source)?;
        if let Some(result) = self.normalize_captured_result(
            source,
            owner,
            &assumptions,
            (parameters, result, binders),
            facts,
        )? {
            return Ok(Shape::Function {
                binders,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            });
        }
        let mut result_equations = ResultEquations::default();
        result_equations.direct_only = scoped;
        if self.inspect_traits && scoped && assumptions.has_equations() {
            result_equations
                .equations
                .extend(
                    self.owner_predicates(owner)
                        .iter()
                        .filter_map(|&(source, predicate)| {
                            (matches!(predicate, Predicate::ProjectionEq(..))
                                && !self.has_erased_binder(source))
                            .then_some((predicate, EquationOrigin::Caller))
                        }),
                );
        }
        assumptions.elaborate_projection_contracts(
            self,
            source,
            roots.iter().copied(),
            1,
            (
                None,
                None,
                self.inspect_traits.then_some(&mut result_equations),
                None,
            ),
        )?;
        if !result_equations.equations.is_empty() {
            self.retain_signature_equation_inputs(
                owner,
                binders,
                &roots,
                &assumptions,
                result_equations,
            )?;
        }
        if assumptions.has_equations() {
            self.normalize_signature_types(
                (owner, source),
                &assumptions,
                (&mut roots, binders),
                facts,
                scoped_facts,
            )?;
        }
        if let Some(target) = projected_self {
            *target = roots[arity + 1];
        }
        let parameters = self.typed.types.lists.intern(&roots[..arity]);
        Ok(Shape::Function {
            binders,
            parameters,
            result: roots[arity],
            unsafe_,
            abi,
            variadic,
        })
    }

    fn normalize_signature_types(
        &mut self,
        (owner, source): (DefId, Site),
        assumptions: &Assumptions,
        (signature, binders): (&mut [TypeId], u32),
        facts: &mut [(Site, Term)],
        scoped_facts: &[(usize, u32)],
    ) -> Result<()> {
        let types = &self.typed.types;
        let mut positions = HashMap::default();
        let mut roots = Vec::new();
        let mut scopes = scoped_facts.iter().copied().peekable();
        let annotations = facts.iter().enumerate().filter_map(|(index, &(_, term))| {
            signature_annotation_scope(types, term, index, &mut scopes)
        });
        // Repeated source annotations and signature entries share one
        // normalization for each canonical type and binder depth.
        for key in signature.iter().map(|&ty| (ty, 0)).chain(annotations) {
            if types.contains_projection(key.0) {
                positions.entry(key).or_insert_with(|| {
                    let index = roots.len();
                    roots.push(key);
                    index
                });
            }
        }
        let mut proof = (self.inspect_traits
            && assumptions
                .quantified
                .as_ref()
                .is_some_and(|premises| premises.has_equations()))
        .then(|| SignatureEquationProof::new(binders));
        ConstraintTypes::default().normalize_scoped_roots(
            self,
            source,
            roots.iter_mut().map(|(ty, depth)| (ty, *depth)),
            NormalizationScope {
                equations: Some(assumptions),
                signature: proof.as_mut(),
                ..Default::default()
            },
            &mut |_, _, _, _| Ok(None),
        )?;
        if let Some(proof) = proof.filter(|proof| proof.uses_captures) {
            self.record_quantified_signature_captures(owner, proof.empty_capture)?;
        }
        let result_for = |key| positions.get(&key).map(|&index| roots[index].0);
        for ty in signature {
            *ty = result_for((*ty, 0)).unwrap_or(*ty);
        }
        let mut scopes = scoped_facts.iter().copied().peekable();
        for (index, (site, term)) in facts.iter_mut().enumerate() {
            let types = &self.typed.types;
            if let Some(key @ (ty, _)) =
                signature_annotation_scope(types, *term, index, &mut scopes)
                && let Some(result) = result_for(key)
                && (types.has_regions(ty) || !types.has_regions(result))
            {
                if self.inspect_traits && result != ty {
                    let original = self
                        .typed
                        .normalized_node(*site)
                        .map_or(ty, |(original, _)| original);
                    self.typed.retain_normalized_node(*site, original, result);
                }
                *term = result.into();
            }
        }
        Ok(())
    }

    fn retain_signature_equation_inputs(
        &mut self,
        owner: DefId,
        binders: u32,
        roots: &[TypeId],
        assumptions: &Assumptions,
        result_equations: ResultEquations,
    ) -> FactResult<()> {
        let mut written = HashMap::<TypeId, EquationOrigin>::default();
        for (equation, origin) in result_equations.equations {
            let Predicate::ProjectionEq(left, right) = equation else {
                unreachable!()
            };
            if assumptions.equation_result(&self.typed.types, left) == Some(right) {
                written
                    .entry(left)
                    .and_modify(|previous| *previous = (*previous).max(origin))
                    .or_insert(origin);
            }
        }
        let mut walk = NominalApplications::default();
        let mut used = Vec::new();
        let mut recursive = Vec::new();
        let mut scoped = Vec::new();
        let mut caller_equations = Vec::new();
        walk.start(roots.iter().copied());
        while let Some((projection, nesting)) = walk.next_projection(&self.typed.types) {
            if let Some(origin) = written.remove(&projection) {
                if result_equations.direct_only {
                    if nesting == 0 && binders != 0 {
                        let result = assumptions
                            .equation_result(&self.typed.types, projection)
                            .ok_or(Missing("associated type equation result"))?;
                        if origin == EquationOrigin::Caller {
                            caller_equations.push((projection, result));
                        } else {
                            scoped.push((projection, result));
                        }
                    }
                    continue;
                }
                let (member, goal) = self.projection_goal(projection);
                if origin == EquationOrigin::Member
                    && assumptions.equation_result(&self.typed.types, projection)
                        == Some(goal.subject)
                    && self.recursive_member_equation(member).is_some()
                    && matches!(self.typed.types.get(goal.subject), Shape::Projection(prerequisite, _, lifetimes, arguments)
                        if prerequisite == member && (lifetimes, arguments) == (goal.lifetimes, goal.arguments))
                {
                    recursive.push(projection);
                }
                used.push((goal.subject, origin));
            }
        }
        if result_equations.direct_only {
            if !scoped.is_empty() {
                self.retain_bound_signature_equations(owner, binders, scoped)?;
            }
            if !caller_equations.is_empty() {
                self.retain_caller_signature_equations(owner, binders, caller_equations)?;
            }
        } else {
            self.retain_folded_inputs(owner, used, recursive)?;
        }
        Ok(())
    }
}

fn signature_annotation_scope(
    types: &Types,
    term: Term,
    index: usize,
    scopes: &mut std::iter::Peekable<impl Iterator<Item = (usize, u32)>>,
) -> Option<(TypeId, u32)> {
    let recorded = scopes.next_if(|&(fact, _)| fact == index);
    let ty = term.concrete()?;
    if !types.contains_projection(ty) {
        return None;
    }
    let depth = if types.has_regions(ty) {
        recorded?.1
    } else {
        0
    };
    Some((ty, depth))
}

#[derive(Default)]
struct ConstraintTypes {
    completed: HashMap<(TypeId, u32), TypeId>,
    active: HashSet<(TypeId, u32)>,
    callable: Option<Box<CallableNormalization>>,
    reject_cycles: bool,
    unselected_root: Option<TypeId>,
}

#[derive(Default)]
struct CallableNormalization {
    lexical: LexicalScopes,
    terms: Terms,
    substitute: Scratch,
    static_shape: regions::substitute::Substituter,
}

#[derive(Default)]
pub(in crate::names::types::declarations::traits) struct PredicateTypeGraph(ConstraintTypes);

#[derive(Default)]
pub(super) struct CallableEquationWork {
    types: PredicateTypeGraph,
    comparison: Terms,
    opaque_captures: Option<Box<regions::substitute::WitnessRebase>>,
}

impl PredicateTypeGraph {
    pub(in crate::names::types::declarations::traits) fn clear(&mut self) {
        self.0.completed.clear();
        self.0.active.clear();
    }
}

#[derive(Clone, Copy)]
pub(super) enum Normalization<'a> {
    Constraint,
    PendingCondition(&'a Cell<bool>, Option<TypeId>),
    RequiredProjection,
    CallableEquation,
    CallableQuantified,
    QuantifiedCallableInput(TypeId),
    ForwardedOutput(TypeId),
    Conformance { restricted: bool, nesting: u32 },
    ConstantResult(Application),
    FormedPredicates,
    HeaderInput(DefId),
}

#[derive(Default)]
struct NormalizationScope<'a> {
    nesting: u32,
    equations: Option<&'a Assumptions>,
    header: Option<DefId>,
    written_keys: bool,
    signature: Option<&'a mut SignatureEquationProof>,
    callable_scopes: bool,
}

type LexicalProjection<'a> = Option<(&'a mut LexicalScopes, u32)>;

struct NormalizationFrame {
    pending: std::vec::IntoIter<DeferredProjection>,
    nesting: u32,
    resume: Option<NormalizeResult>,
}

struct NormalizeResult {
    key: (TypeId, u32),
    root: Term,
    destination: Term,
    checkpoint: Checkpoint,
}

impl ConstraintTypes {
    fn normalize_roots(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        roots: &mut [TypeId],
        scope: NormalizationScope<'_>,
        select: &mut impl FnMut(
            &mut Checker<'_>,
            TypeId,
            (TypeId, u32),
            LexicalProjection<'_>,
        ) -> Result<Option<TypeId>>,
    ) -> Result<()> {
        self.normalize_scoped_roots(
            checker,
            source,
            roots.iter_mut().map(|root| (root, 0)),
            scope,
            select,
        )
    }

    fn normalize_scoped_roots<'a>(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        roots: impl IntoIterator<Item = (&'a mut TypeId, u32)>,
        scope: NormalizationScope<'_>,
        select: &mut impl FnMut(
            &mut Checker<'_>,
            TypeId,
            (TypeId, u32),
            LexicalProjection<'_>,
        ) -> Result<Option<TypeId>>,
    ) -> Result<()> {
        let mut standalone = Terms::default();
        let mut pending = Vec::new();
        let mut substituted = Vec::new();
        let mut callable = scope
            .callable_scopes
            .then(|| self.callable.take().unwrap_or_default());
        let (terms, mut lexical, substitute, static_shape) = match callable.as_deref_mut() {
            Some(work) => (
                &mut work.terms,
                Some(&mut work.lexical),
                Some(&mut work.substitute),
                Some(&mut work.static_shape),
            ),
            None => (&mut standalone, None, None, None),
        };
        let mut subst = Substitute::new(
            &mut checker.typed.types,
            terms,
            checker.graph,
            source,
            |_| None,
        )
        .collect_projections(&mut pending)
        .in_callable_scopes(lexical.as_deref_mut());
        let apply = |subst: &mut Substitute<'_, _>| {
            for (root, depth) in roots {
                if subst.types().contains_projection(*root) {
                    let term = subst.apply_at_depth(*root, depth)?;
                    substituted.push((root, term));
                }
            }
            Ok(())
        };
        if let Some(scratch) = substitute {
            subst.reuse(scratch, apply)?;
        } else {
            apply(&mut subst)?;
        }
        if let Some(erase) = static_shape
            && pending.iter().any(|projection| {
                projection.depth != 0 && checker.typed.types.has_regions(projection.original)
            })
        {
            for (root, _) in &substituted {
                erase.retain_static_callable_shape(&mut checker.typed.types, **root, 0);
            }
        }
        if !substituted.is_empty() {
            self.resolve_pending(checker, source, terms, pending, (scope, lexical), select)?;
        }
        for (root, term) in substituted {
            *root = terms
                .finish_known(&mut checker.typed.types, term)
                .map_err(|failure| checker.error(source, failure.message()))?
                .ok_or(Missing("finished type"))?;
        }
        if let Some(mut callable) = callable {
            callable.lexical.clear();
            callable.terms.reset();
            self.callable = Some(callable);
        }
        Ok(())
    }

    fn resolve_pending(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        pending: Vec<DeferredProjection>,
        (scope, mut lexical): (NormalizationScope<'_>, Option<&mut LexicalScopes>),
        select: &mut impl FnMut(
            &mut Checker<'_>,
            TypeId,
            (TypeId, u32),
            LexicalProjection<'_>,
        ) -> Result<Option<TypeId>>,
    ) -> Result<()> {
        let NormalizationScope {
            nesting,
            equations,
            header,
            written_keys,
            mut signature,
            ..
        } = scope;
        let opaque_callable = equations
            .filter(|assumptions| assumptions.source_body)
            .and_then(|assumptions| {
                checker
                    .graph
                    .callable_output_member()
                    .map(|member| (assumptions, member))
            });
        let mut matching = EquationMatchWork::default();
        let mut frames = vec![NormalizationFrame {
            pending: pending.into_iter(),
            nesting,
            resume: None,
        }];
        while let Some(frame) = frames.last_mut() {
            let Some(mut request) = frame.pending.next() else {
                let frame = frames.pop().ok_or(Missing("active frame"))?;
                if let Some(resume) = frame.resume {
                    let result = terms
                        .finish_known(&mut checker.typed.types, resume.root)
                        .map_err(|failure| checker.error(source, failure.message()))?
                        .ok_or(Missing("finished type"))?;
                    terms.resolve_checkpoint(resume.checkpoint, false);
                    self.complete(resume.key, result);
                    Self::bind(checker, source, terms, resume.destination, result)?;
                }
                continue;
            };
            let (nesting, lexical_id) = if let Some(path) = &lexical {
                (path.depth(request.depth), request.depth)
            } else {
                (frame.nesting + request.depth, 0)
            };
            let destination = request.result;
            // Exact equations are keyed by the written application. When an
            // input also has an equation, rebuilding the parent first can
            // erase the only key that proves the result.
            let original = request.original;
            let proof = signature
                .as_deref_mut()
                .filter(|_| nesting == 0 && !self.completed.contains_key(&(original, nesting)));
            let exact = match equations {
                Some(equations) => equations.equation_in_scope(
                    checker,
                    source,
                    original,
                    (nesting, proof),
                    &mut matching,
                )?,
                None => None,
            };
            let ty = if exact.is_some() {
                original
            } else {
                if let Some((assumptions, output)) = opaque_callable
                    && request.member == output
                    && let Shape::Projection(_, subject, ..) = checker.typed.types.get(original)
                    && assumptions.has_opaque_contract(subject)
                {
                    // The callable's contract is indexed by the applied
                    // opaque receiver. Normalize its arguments in place.
                    request.subject = subject.into();
                }
                Self::projection(checker, source, terms, request)?
            };
            // Separate written projections can select the same normalized
            // application and still need independent result witnesses.
            let key = (
                if written_keys { original } else { ty },
                if lexical.is_some() {
                    lexical_id
                } else {
                    nesting
                },
            );
            if let Some(&known) = self.completed.get(&key) {
                Self::bind(checker, source, terms, destination, known)?;
                continue;
            }
            if !self.active.insert(key) {
                if self.reject_cycles && checker.closed_trait(checker.projection_goal(ty).1) {
                    return Err(checker.error(source, "cycle in associated type normalization"));
                }
                Self::bind(checker, source, terms, destination, ty)?;
                continue;
            }
            checker.spend_trait_work(source)?;
            if frames.len() > 128 {
                return Err(checker.error(
                    source,
                    "associated type normalization work budget exhausted",
                ));
            }
            if let Some(owner) = header {
                checker.retain_default_projection(owner, source, ty, nesting)?;
            }
            let equation = match (exact, equations) {
                (None, Some(equations)) if ty != original => equations.equation_in_scope(
                    checker,
                    source,
                    ty,
                    (nesting, None),
                    &mut matching,
                )?,
                _ => exact,
            };
            let selected = match equation {
                Some(result) => Some(result),
                None => select(
                    checker,
                    ty,
                    (original, nesting),
                    lexical.as_deref_mut().map(|path| (path, lexical_id)),
                )?,
            };
            if selected.is_some() && self.unselected_root == Some(original) {
                self.unselected_root = None;
            }
            if selected == Some(ty) && self.reject_cycles {
                return Err(checker.error(source, "cycle in associated type normalization"));
            }
            let result = selected.unwrap_or(ty);
            if result == ty || !checker.typed.types.contains_projection(result) {
                self.complete(key, result);
                Self::bind(checker, source, terms, destination, result)?;
                continue;
            }

            // The selected type starts from canonical inputs. Its inference
            // slots are independent and can be reclaimed before binding the parent.
            let checkpoint = terms.checkpoint();
            let mut pending = Vec::new();
            let root = Substitute::new(
                &mut checker.typed.types,
                terms,
                checker.graph,
                source,
                |_| None,
            )
            .collect_projections(&mut pending)
            .in_callable_scopes(lexical.as_deref_mut())
            .apply_at_depth(result, lexical_id)?;
            frames.push(NormalizationFrame {
                pending: pending.into_iter(),
                nesting: if lexical.is_some() { 0 } else { nesting },
                resume: Some(NormalizeResult {
                    key,
                    root,
                    destination,
                    checkpoint,
                }),
            });
        }
        Ok(())
    }

    fn complete(&mut self, key: (TypeId, u32), result: TypeId) {
        self.active.remove(&key);
        self.completed.insert(key, result);
    }

    fn projection(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        request: DeferredProjection,
    ) -> Result<TypeId> {
        let goal = Goal {
            definition: checker.typed.types.declaring_trait(request.member),
            subject: request.subject,
            lifetimes: request.regions,
            arguments: request.arguments,
            assumption_only: false,
            origin: None,
        };
        let application = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?
            .ok_or(Missing("resolved projection"))?;
        if let Some(family) = request.family {
            let family = family
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(source, failure.message()))?
                .ok_or_else(|| {
                    checker.error(source, "associated family arguments remain unresolved")
                })?;
            return Ok(checker.family_projection(request.member, application, family));
        }
        Ok(checker
            .typed
            .types
            .intern(application.projection(request.member)))
    }

    fn bind(
        checker: &Checker<'_>,
        source: Site,
        terms: &mut Terms,
        destination: Term,
        result: TypeId,
    ) -> Result<()> {
        terms
            .relate(
                &checker.typed.types,
                destination,
                result.into(),
                Relation::Equal,
                false,
            )
            .map_err(|failure| checker.error(source, failure.message()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppliedProjection {
    Inherent,
    Required,
    Overlap,
}

impl TraitProof {
    pub(super) fn match_inherent_projections(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        projections: Vec<DeferredProjection>,
    ) -> Result<bool> {
        self.equate_applied_projections(
            (checker, source, terms),
            assumptions,
            projections,
            AppliedProjection::Inherent,
            None,
        )
        .map(|result| result.is_ok())
    }

    pub(super) fn match_header_projections(
        &mut self,
        (checker, source, terms): super::ProofContext<'_, '_>,
        assumptions: &Assumptions,
        projections: Vec<DeferredProjection>,
        preview: bool,
        deferred: Option<&mut Vec<DeferredProjection>>,
    ) -> Result<std::result::Result<(), Failure>> {
        if preview {
            let complete = projections::LocalProjections::preview_projection_shapes(
                (&mut Self::default(), false),
                checker,
                (source, 0),
                terms,
                Some(assumptions),
                projections,
            )?;
            return Ok(if complete {
                Ok(())
            } else {
                Err(Failure::Unresolved)
            });
        }
        self.equate_applied_projections(
            (checker, source, terms),
            assumptions,
            projections,
            AppliedProjection::Required,
            deferred,
        )
    }

    pub(in crate::names::types::declarations::traits) fn project_overlap_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        projections: Vec<DeferredProjection>,
    ) -> Result<bool> {
        self.start_application_normalization();
        self.start_body();
        let result = self.equate_applied_projections(
            (checker, source, terms),
            &Assumptions::default(),
            projections,
            AppliedProjection::Overlap,
            None,
        )?;
        Ok(!matches!(result, Err(Failure::Mismatch | Failure::Occurs)))
    }

    fn equate_applied_projections(
        &mut self,
        (checker, source, terms): super::ProofContext<'_, '_>,
        assumptions: &Assumptions,
        projections: Vec<DeferredProjection>,
        mode: AppliedProjection,
        mut deferred: Option<&mut Vec<DeferredProjection>>,
    ) -> Result<std::result::Result<(), Failure>> {
        let required = mode == AppliedProjection::Required;
        for mut request in projections {
            let goal = Goal {
                definition: checker.typed.types.declaring_trait(request.member),
                assumption_only: false,
                origin: None,
                subject: request.subject,
                lifetimes: request.regions,
                arguments: std::mem::take(&mut request.arguments),
            };
            let mut application = goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(source, failure.message()))?;
            if application.is_none()
                && required
                && checker.for_lowir
                && !checker.inspect_traits
                && request.depth == 0
                && request.family.is_none()
                && goal.lifetimes == List::EMPTY
                && goal.arguments.is_empty()
                && matches!(
                    terms.shape(&checker.typed.types, terms.find_root(goal.subject)),
                    Some(Shape::Array(..))
                )
                && let Some(result) = terms
                    .finish_known(&mut checker.typed.types, request.result)
                    .map_err(|failure| checker.error(source, failure.message()))?
            {
                // An impl such as Collect<A::Item> for Rows<A> can identify
                // an element of A = [_; N] from the known collected item.
                // Preview the equation and still prove the full projection
                // below before this header can match.
                Self::infer_open_member_equation(
                    checker,
                    source,
                    terms,
                    assumptions,
                    goal.subject,
                    (request.member, List::EMPTY, List::EMPTY, result),
                )?;
                application = goal
                    .resolve(&mut checker.typed.types, terms)
                    .map_err(|failure| checker.error(source, failure.message()))?;
            }
            let Some(application) = application else {
                if let Some(pending) = deferred.as_deref_mut() {
                    request.arguments = goal.arguments;
                    pending.push(request);
                    continue;
                }
                if required {
                    return Ok(Err(Failure::Unresolved));
                }
                // Inherent lookup can settle inference in the selected call.
                continue;
            };
            let family = if let Some(family) = request.family.take() {
                let Some(resolved) = family
                    .resolve(&mut checker.typed.types, terms)
                    .map_err(|failure| checker.error(source, failure.message()))?
                else {
                    if let Some(pending) = deferred.as_deref_mut() {
                        request.arguments = goal.arguments;
                        request.family = Some(family);
                        pending.push(request);
                        continue;
                    }
                    if required {
                        return Ok(Err(Failure::Unresolved));
                    }
                    continue;
                };
                resolved
            } else {
                (List::EMPTY, List::EMPTY)
            };
            let original = checker.family_projection(request.member, application, family);
            if request.depth != 0 && checker.typed.types.has_regions(original) {
                if required {
                    return Ok(Err(Failure::Unresolved));
                }
                continue;
            }
            let result = if mode == AppliedProjection::Overlap
                && (!checker.closed_trait(application) || checker.typed.types.has_regions(original))
            {
                // An object can fix this result even when another impl
                // or a different object lifetime could match the header.
                assumptions.object_projection_equation(checker, source, original, application, 0)?
            } else if mode == AppliedProjection::Inherent {
                Some(self.normalize_constraint_type(checker, source, assumptions, original)?)
            } else {
                let mut roots = [original];
                self.normalize_constraint_roots_with(
                    checker,
                    source,
                    assumptions,
                    &mut roots,
                    (
                        Normalization::RequiredProjection,
                        &mut ConstraintTypes::default(),
                    ),
                )?;
                Some(roots[0])
            };
            let Some(result) = result else { continue };
            if mode == AppliedProjection::Overlap
                && (checker.typed.types.contains_projection(result)
                    || !self.requirements.is_empty()
                    || !self.equalities.is_empty())
            {
                self.start_application_normalization();
                continue;
            }
            let checkpoint = (mode == AppliedProjection::Overlap).then(|| terms.checkpoint());
            let related = terms.relate(
                &checker.typed.types,
                request.result,
                result.into(),
                Relation::TraitEqual,
                true,
            );
            if let Some(checkpoint) = checkpoint {
                terms.resolve_checkpoint(checkpoint, related.is_ok());
            }
            match related {
                Ok(()) if required => self.equalities.extend(terms.region_pairs.iter().copied()),
                Ok(()) => {}
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(
                    Failure::OpaqueProjection | Failure::Unresolved | Failure::EscapingTraitBinder,
                ) if mode == AppliedProjection::Overlap => {}
                Err(failure) => return Ok(Err(failure)),
            }
        }
        Ok(Ok(()))
    }

    pub(in crate::names::types::declarations::traits) fn normalize_declaration_predicate(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        predicate: Predicate,
        proof: &mut regions::Proof,
    ) -> Result<Predicate> {
        let mut normalize =
            |ty| self.normalize_declaration_type(checker, source, assumptions, ty, proof);
        Ok(match predicate {
            Predicate::Capability(ty, cap, cause) => {
                Predicate::Capability(normalize(ty)?, cap, cause)
            }
            Predicate::Type(ty, region) => Predicate::Type(normalize(ty)?, region),
            Predicate::WellFormed(ty) => Predicate::WellFormed(normalize(ty)?),
            _ => predicate,
        })
    }

    pub(in crate::names::types::declarations) fn prove_type_requirement(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        predicate: Predicate,
        proof: &mut regions::Proof,
    ) -> Result<bool> {
        match predicate {
            Predicate::Trait(goal) => {
                self.prove_application(checker, source, terms, assumptions, goal, proof)
            }
            Predicate::ProjectionEq(left, right) => {
                self.prove_projection_equality(checker, source, assumptions, (left, right), proof)
            }
            Predicate::ForAll(id) => self.prove_quantified_requirement(
                checker,
                source,
                terms,
                assumptions,
                checker.typed.quantified(id),
                proof,
            ),
            _ => unreachable!(),
        }
    }

    pub(in crate::names::types) fn prove_quantified_requirement(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        clause: regions::quantified::Clause,
        proof: &mut regions::Proof,
    ) -> Result<bool> {
        let lifetimes: Vec<_> = (0..clause.regions)
            .map(|_| proof.open_projection_binder())
            .collect();
        self.prove_opened_quantified_requirement(
            checker,
            source,
            terms,
            assumptions,
            (clause, &lifetimes),
            proof,
        )
    }

    pub(in crate::names::types::declarations::traits) fn prove_quantified_argument_equality(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        clause: regions::quantified::Clause,
        proof: &mut regions::Proof,
    ) -> Result<bool> {
        let checkpoint = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let lifetimes: Vec<_> = (0..clause.regions)
            .map(|_| proof.open_projection_binder())
            .collect();
        let mut substitute = regions::substitute::Substituter::default();
        let Predicate::ProjectionEq(left, right) =
            clause.open(&mut checker.typed.types, &mut substitute, &lifetimes)
        else {
            unreachable!()
        };
        self.prove_declaration_equality(
            checker,
            source,
            assumptions,
            (left, right),
            proof,
            (checkpoint, revision, u32::from(clause.regions != 0)),
        )
    }

    pub(in crate::names::types::declarations::traits) fn prove_opened_quantified_requirement(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (clause, lifetimes): (regions::quantified::Clause, &[Region]),
        proof: &mut regions::Proof,
    ) -> Result<bool> {
        let mut substitute = regions::substitute::Substituter::default();
        let predicate = clause.open(&mut checker.typed.types, &mut substitute, lifetimes);
        let depth = u32::from(clause.regions != 0);
        match predicate {
            Predicate::Trait(goal) => self
                .check_declaration_application_at(
                    (checker, source, terms),
                    assumptions,
                    goal,
                    proof,
                    (depth != 0, depth),
                )
                .map(|result| result.is_some()),
            Predicate::ProjectionEq(left, right) => self.prove_projection_equality_at(
                checker,
                source,
                assumptions,
                (left, right),
                proof,
                depth,
            ),
            _ => {
                proof.predicate(&checker.typed, predicate, false, source);
                Ok(true)
            }
        }
    }

    pub(in crate::names::types::declarations::traits) fn normalize_declaration_type(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        ty: TypeId,
        proof: &mut regions::Proof,
    ) -> Result<TypeId> {
        if !checker.typed.types.contains_projection(ty) {
            return Ok(ty);
        }
        let ty = self.normalize_required_type(
            checker,
            source,
            assumptions,
            ty,
            (proof.declaration_witness_base(), None, 0),
        )?;
        self.register_region_witnesses(proof, source)?;
        self.require_regions(&checker.typed, source, proof);
        Ok(ty)
    }

    pub(in crate::names::types::declarations::traits) fn normalize_conformance_results(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        roots: &mut [TypeId],
        (proof, restricted, nesting): (&mut regions::Proof, bool, u32),
        graph: &mut PredicateTypeGraph,
    ) -> Result<()> {
        graph.clear();
        graph.0.reject_cycles = false;
        self.start_application_normalization();
        self.next_witness = Some(proof.declaration_witness_base());
        self.start_quantified_witnesses(nesting);
        self.normalize_constraint_roots_with(
            checker,
            source,
            assumptions,
            roots,
            (
                Normalization::Conformance {
                    restricted,
                    nesting,
                },
                &mut graph.0,
            ),
        )?;
        self.register_region_witnesses(proof, source)?;
        self.require_regions(&checker.typed, source, proof);
        Ok(())
    }

    pub(in crate::names::types) fn normalize_required_type(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        ty: TypeId,
        (witness, constant_parent, depth): (NonZeroU32, Option<Application>, u32),
    ) -> Result<TypeId> {
        self.normalize_required_root(
            checker,
            source,
            assumptions,
            ty,
            (witness, constant_parent, depth),
            false,
        )
    }

    pub(in crate::names::types::declarations::traits) fn normalize_required_projection(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        ty: TypeId,
        (witness, depth): (NonZeroU32, u32),
    ) -> Result<TypeId> {
        self.normalize_required_root(
            checker,
            source,
            assumptions,
            ty,
            (witness, None, depth),
            true,
        )
    }

    fn normalize_required_root(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        ty: TypeId,
        (witness, constant_parent, depth): (NonZeroU32, Option<Application>, u32),
        require_selection: bool,
    ) -> Result<TypeId> {
        self.requirements.clear();
        self.equalities.clear();
        self.next_witness = Some(witness);
        self.start_quantified_witnesses(depth);
        self.witness_mode = if depth != 0 && checker.listing.semantics {
            WitnessMode::Fresh
        } else {
            WitnessMode::Matched
        };
        let has_projected_call_inputs = matches!(
            checker.typed.types.get(ty),
            Shape::Projection(_, subject, _, arguments)
                if checker.typed.types.contains_projection(subject)
                    || checker
                        .typed
                        .types
                        .arguments
                        .get(arguments)
                        .iter()
                        .any(|&arg| {
                            matches!(
                                arg,
                                Argument::Type(ty)
                                    if ty.may_contain_projection(&checker.typed.types)
                            )
                        })
        );
        if checker.is_builtin_call_output(ty) && !has_projected_call_inputs {
            return self
                .select_call_output(checker, source, assumptions, ty)
                .map(|result| result.unwrap_or(ty));
        }
        let mut roots = [ty];
        let mode = if require_selection {
            Normalization::RequiredProjection
        } else {
            constant_parent.map_or(Normalization::Constraint, Normalization::ConstantResult)
        };
        let mut graph = ConstraintTypes {
            unselected_root: require_selection.then_some(ty),
            ..Default::default()
        };
        self.normalize_constraint_roots_with(
            checker,
            source,
            assumptions,
            &mut roots,
            (mode, &mut graph),
        )?;
        if graph.unselected_root.is_some() {
            self.requirements.clear();
            self.equalities.clear();
            self.restore_witnesses(Some(witness));
            return Ok(ty);
        }
        Ok(roots[0])
    }

    pub(super) fn select_with_normalized_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        key: Option<Application>,
    ) -> Result<Outcome> {
        let pending = Cell::new(false);
        if let Some(application) = key
            && !assumptions.contains(application)
            && checker.typed.traits.results.is_some()
            && application.contains_projection(&checker.typed.types)
        {
            let first_input_equation = self.equalities.len();
            let input_start = self.mark_condition_order()?;
            // In witness-free lookup, the parent of this projection can
            // still owe a quantified premise. Track only the receiver's
            // projection, not unrelated projections in the arguments.
            let mode = if self.next_witness.is_none()
                && matches!(
                    checker.typed.types.get(application.subject),
                    Shape::Projection(..)
                ) {
                Normalization::PendingCondition(&pending, Some(application.subject))
            } else {
                Normalization::Constraint
            };
            let key =
                self.normalize_application_inputs(checker, source, assumptions, application, mode)?;
            if key != application {
                let end_input_equations = self.equalities.len();
                let input_end = self.mark_condition_order()?;
                let revised = Goal::from_application(&checker.typed.types, key);
                let revised = Goal {
                    origin: goal.origin,
                    assumption_only: goal.assumption_only,
                    ..revised
                };
                let outcome =
                    self.select_key(checker, source, terms, assumptions, &revised, Some(key))?;
                let types = &checker.typed.types;
                if let Some((first, last)) = input_start.zip(input_end)
                    && matches!(outcome, Outcome::Proven(_))
                {
                    self.move_condition_inputs_after_comparison(first, last)?;
                } else if checker.inspect_traits
                    && self.depth == 1
                    && first_input_equation < end_input_equations
                    && first_input_equation >= self.alias_equalities as usize
                    && matches!(outcome, Outcome::Proven(Evidence::Implemented { .. }))
                    && matches!(types.get(application.subject), Shape::Projection(member, ..)
                        if types.declaring_trait(member) == key.definition)
                    && !types.has_regions(key.subject)
                    && key.has_concrete_inputs(types)
                {
                    // Retain the structural shape of the recursive receiver.
                    // Its normalization proof and the selected impl keep
                    // their own witnesses, with the parent comparison first.
                    let scratch = self.projection_regions.get_or_insert_with(Box::default);
                    scratch.reset();
                    retain_condition_shape(&mut checker.typed.types, scratch, application.subject);
                    self.equalities[first_input_equation..]
                        .rotate_left(end_input_equations - first_input_equation);
                }
                return Ok(outcome);
            }
        }
        let outcome = self.select_uncached(checker, source, terms, assumptions, goal, key)?;
        Ok(if pending.get() && matches!(outcome, Outcome::Missing) {
            // Absence on the unreduced receiver is not a negative proof.
            Outcome::Deferred
        } else {
            outcome
        })
    }

    pub(in crate::names::types::declarations::traits) fn normalize_application(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        application: Application,
    ) -> Result<Application> {
        self.normalize_application_inputs(
            checker,
            source,
            assumptions,
            application,
            Normalization::Constraint,
        )
    }

    fn normalize_application_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        application: Application,
        mode: Normalization<'_>,
    ) -> Result<Application> {
        // A prepared opaque callable's premises belong to its applied type.
        // Rewriting its captures would change the key used to find them.
        let first = usize::from(
            assumptions.source_body
                && assumptions.has_opaque_contract(application.subject)
                && checker
                    .graph
                    .source_call_kind(application.definition)
                    .is_some(),
        );
        if self.captures_callable_scopes()
            || self
                .implementation_conditions
                .as_ref()
                .is_some_and(|work| work.in_scope())
        {
            let work = self
                .implementation_conditions
                .get_or_insert_with(Box::default);
            let mut graph = work.normalization.take().unwrap_or_default();
            let result = application.normalize_type_inputs(checker, |checker, roots| {
                self.normalize_constraint_roots_with(
                    checker,
                    source,
                    assumptions,
                    &mut roots[first..],
                    (mode, &mut graph.0),
                )
            });
            graph.clear();
            self.implementation_conditions
                .as_mut()
                .ok_or(Missing("implementation conditions"))?
                .normalization = Some(graph);
            return result;
        }
        application.normalize_type_inputs(checker, |checker, roots| {
            self.normalize_constraint_roots_with(
                checker,
                source,
                assumptions,
                &mut roots[first..],
                (mode, &mut ConstraintTypes::default()),
            )
        })
    }

    pub(in crate::names::types::declarations::traits) fn start_application_normalization(
        &mut self,
    ) {
        self.requirements.clear();
        self.equalities.clear();
        self.next_witness = None;
        self.witness_mode = WitnessMode::Matched;
    }

    pub(in crate::names::types::declarations::traits) fn normalize_specialization_header(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        header: Application,
    ) -> Result<Option<Application>> {
        self.start_application_normalization();
        let normalized = header.normalize_type_inputs(checker, |checker, roots| {
            self.normalize_constraint_roots_with(
                checker,
                source,
                assumptions,
                roots,
                (
                    Normalization::RequiredProjection,
                    &mut ConstraintTypes::default(),
                ),
            )
        })?;
        Ok((self.requirements.is_empty() && self.equalities.is_empty()).then_some(normalized))
    }

    pub(in crate::names::types::declarations::traits) fn normalize_formed_predicate_types(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        roots: &mut [TypeId],
        graph: &mut PredicateTypeGraph,
    ) -> Result<()> {
        self.start_application_normalization();
        graph.clear();
        self.normalize_constraint_roots_with(
            checker,
            source,
            assumptions,
            roots,
            (Normalization::FormedPredicates, &mut graph.0),
        )
    }

    pub(in crate::names::types) fn check_projection_equality(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        (left, right): (TypeId, TypeId),
        witness_base: Option<NonZeroU32>,
    ) -> Result<bool> {
        self.check_projection_equality_at(
            checker,
            source,
            assumptions,
            (left, right),
            witness_base,
            ProjectionEqualityScope::Declaration {
                depth: 0,
                preserve_witness: false,
            },
        )
    }

    pub(in crate::names::types) fn check_projection_equality_at(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        (left, right): (TypeId, TypeId),
        witness_base: Option<NonZeroU32>,
        scope: ProjectionEqualityScope,
    ) -> Result<bool> {
        let (depth, preserve_witness) = match scope {
            ProjectionEqualityScope::Declaration {
                depth,
                preserve_witness,
            } => (depth, preserve_witness),
            ProjectionEqualityScope::CallableQuantified
            | ProjectionEqualityScope::CallableResultContract => (1, true),
        };
        let callable = matches!(
            scope,
            ProjectionEqualityScope::CallableQuantified
                | ProjectionEqualityScope::CallableResultContract
        );
        self.requirements.clear();
        self.equalities.clear();
        self.next_witness = witness_base;
        self.start_quantified_witnesses(depth);
        self.witness_mode = if preserve_witness {
            WitnessMode::Fresh
        } else {
            WitnessMode::Matched
        };
        if checker.is_call_output(left) {
            let Some(result) = self.select_call_output(checker, source, assumptions, left)? else {
                return Ok(false);
            };
            let selected = self.equalities.len();
            let right = self.normalize_constraint_type(checker, source, assumptions, right)?;
            let equal = self.equate_normalized_results(
                checker,
                source,
                [result, right],
                Relation::Equal,
                &mut Terms::default(),
            )?;
            if callable {
                self.equalities.rotate_left(selected);
            }
            return Ok(equal);
        }
        if callable {
            let mut roots = [left, right];
            let (selection, equal) = self.compare_projection_equation(
                checker,
                source,
                assumptions,
                &mut roots,
                (
                    Normalization::CallableQuantified,
                    matches!(scope, ProjectionEqualityScope::CallableResultContract),
                ),
            )?;
            // The result comparison is the callable's obligation. The
            // selected implementation's slot equations support that proof.
            self.equalities.rotate_left(selection);
            Ok(equal)
        } else if depth != 0
            && checker.for_lowir
            && checker.graph.has_source_sysroot()
            && let Shape::Projection(member, subject, ..) = checker.typed.types.get(left)
            && checker.graph.callable_output_member() == Some(member)
            && matches!(checker.typed.types.get(subject), Shape::Parameter(..))
        {
            // Only the written output of this quantified comparison may
            // use the captured regions established by its input premise.
            self.compare_projection_equation(
                checker,
                source,
                assumptions,
                &mut [left, right],
                (Normalization::ForwardedOutput(left), false),
            )
            .map(|(_, equal)| equal)
        } else {
            self.equate_projection_results(checker, source, assumptions, left, right)
        }
    }

    pub(in crate::names::types) fn check_opened_callable_equality(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        (left, right): (TypeId, TypeId),
        witness: NonZeroU32,
    ) -> Result<bool> {
        self.requirements.clear();
        self.equalities.clear();
        self.alias_equalities = 0;
        self.next_witness = Some(witness);
        self.witness_mode = WitnessMode::Fresh;
        let mut roots = [left, right];
        let (matched, equal) = self.compare_projection_equation(
            checker,
            source,
            assumptions,
            &mut roots,
            (Normalization::CallableEquation, false),
        )?;
        if equal
            && roots[0] == roots[1]
            && let Shape::Projection(member, _, _, arguments) = checker.typed.types.get(left)
            && checker.family(member).is_some()
        {
            let typed = &checker.typed;
            let (regions, _) = typed.types.arguments.family_arguments(arguments);
            let regions = typed.types.region_lists.get(regions);
            if !regions.is_empty() && typed.types.has_regions(roots[0]) {
                // A successful folded call still used these opened family
                // inputs in its result comparison. Retain their identities.
                let mut walk = regions::types::Walk::default();
                let free = &walk.summary(typed, roots[0]).free;
                let indexed = (regions.len().min(free.len()) > 8)
                    .then(|| regions.iter().copied().collect::<HashSet<_>>());
                self.equalities
                    .extend(free.iter().copied().filter_map(|region| {
                        (matches!(region, Region::Pending(_))
                            && indexed.as_ref().map_or_else(
                                || regions.contains(&region),
                                |index| index.contains(&region),
                            ))
                        .then_some((region, region))
                    }));
            }
        }
        // The impl match may already equate the lifetime carried by its
        // result. Keep the matching proof's orientation in that case.
        let index: Option<HashSet<_>> = (matched > 8 && self.equalities.len() - matched > 8)
            .then(|| self.equalities[..matched].iter().copied().collect());
        let mut next = matched;
        for position in matched..self.equalities.len() {
            let (left, right) = self.equalities[position];
            let repeated = index.as_ref().map_or_else(
                || self.equalities[..matched].contains(&(right, left)),
                |pairs| pairs.contains(&(right, left)),
            );
            if !repeated {
                self.equalities[next] = (left, right);
                next += 1;
            }
        }
        self.equalities.truncate(next);
        Ok(equal)
    }

    pub(in crate::names::types) fn check_opaque_result_equation(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        (left, right): (TypeId, TypeId),
        witness: NonZeroU32,
    ) -> Result<bool> {
        self.requirements.clear();
        self.equalities.clear();
        self.next_witness = Some(witness);
        self.start_quantified_witnesses(0);
        self.witness_mode = WitnessMode::Fresh;
        let mut work = self.caller_equation.take().unwrap_or_default();
        let result = (|| {
            let mut roots = [left, right];
            self.normalize_constraint_roots_with(
                checker,
                source,
                assumptions,
                &mut roots,
                (Normalization::Constraint, &mut work.types.0),
            )?;
            let captures = work.opaque_captures.get_or_insert_with(Box::default);
            if captures.prepare(witness, self.equalities.iter().copied()) {
                // The proof owns the implementation's opening. The selected
                // result is compared in the defining body's capture scope.
                roots[0] = captures.rewrite_type(&mut checker.typed.types, roots[0]);
                let edges = self.equalities.len();
                for index in 0..edges {
                    let (caller, opened) = self.equalities[index];
                    if matches!(opened, Region::Pending(id) if id >= witness)
                        && matches!(caller, Region::Pending(id) if id < witness)
                    {
                        self.equalities.push((caller, caller));
                    }
                }
                self.equalities.rotate_left(edges);
            }
            work.comparison.reset();
            self.equate_normalized_results(
                checker,
                source,
                roots,
                Relation::Equal,
                &mut work.comparison,
            )
        })();
        work.types.clear();
        self.caller_equation = Some(work);
        result
    }

    fn compare_projection_equation(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        roots: &mut [TypeId; 2],
        (mode, result_contract): (Normalization<'_>, bool),
    ) -> Result<(usize, bool)> {
        let mut work = self.caller_equation.take().unwrap_or_default();
        let normalized = (|| {
            if result_contract
                && !assumptions.has_equations()
                && let Some(result) = self.select_result_contract(
                    checker,
                    source,
                    assumptions,
                    roots[0],
                    (mode, &mut work.types.0),
                )?
            {
                roots[0] = result;
            }
            self.normalize_constraint_roots_with(
                checker,
                source,
                assumptions,
                roots,
                (mode, &mut work.types.0),
            )
        })();
        // Type answers and witness equations belong to this invocation.
        work.types.clear();
        work.comparison.reset();
        let matched = self.equalities.len();
        let relation = if matches!(mode, Normalization::CallableQuantified) {
            Relation::ProjectionResult
        } else {
            Relation::Equal
        };
        let result = normalized.and_then(|()| {
            self.equate_normalized_results(checker, source, *roots, relation, &mut work.comparison)
        });
        self.caller_equation = Some(work);
        Ok((matched, result?))
    }

    fn select_result_contract(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        written: TypeId,
        (mode, graph): (Normalization<'_>, &mut ConstraintTypes),
    ) -> Result<Option<TypeId>> {
        let (member, application) = checker.projection_goal(written);
        if checker.family(member).is_some()
            || !application.contains_projection(&checker.typed.types)
        {
            return Ok(None);
        }
        let applied = application.normalize_type_inputs(checker, |checker, roots| {
            self.normalize_constraint_roots_with(checker, source, assumptions, roots, (mode, graph))
        })?;
        if applied.contains_projection(&checker.typed.types) {
            return Ok(None);
        }
        // The written projection describes the retained equation. Selection
        // needs its completed application, which has no separate result use.
        self.select_constraint_member(
            checker,
            source,
            assumptions,
            &mut Terms::default(),
            (member, applied, None),
            mode,
        )
    }

    pub(in crate::names::types) fn prove_projection_equality(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        (left, right): (TypeId, TypeId),
        proof: &mut regions::Proof,
    ) -> Result<bool> {
        self.prove_projection_equality_at(checker, source, assumptions, (left, right), proof, 0)
    }

    fn prove_projection_equality_at(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        (left, right): (TypeId, TypeId),
        proof: &mut regions::Proof,
        depth: u32,
    ) -> Result<bool> {
        if !self.check_projection_equality_at(
            checker,
            source,
            assumptions,
            (left, right),
            Some(proof.declaration_witness_base()),
            ProjectionEqualityScope::Declaration {
                depth,
                preserve_witness: false,
            },
        )? {
            return Ok(false);
        }
        self.register_region_witnesses(proof, source)?;
        self.require_regions(&checker.typed, source, proof);
        Ok(true)
    }

    pub(in crate::names::types::declarations::traits) fn prove_declaration_equality(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        (left, right): (TypeId, TypeId),
        proof: &mut regions::Proof,
        (checkpoint, revision, depth): (TypeCheckpoint, usize, u32),
    ) -> Result<bool> {
        let witness = proof.declaration_witness_base();
        let proven = self.prove_projection_equality_at(
            checker,
            source,
            assumptions,
            (left, right),
            proof,
            depth,
        )?;
        if proven
            && !self.has_region_evidence(witness)
            && revision == checker.type_publication_revision()
        {
            if checkpoint.has_new_shapes(&checker.typed.types) {
                proof.forget_type_summaries();
                self.start_body();
            }
            checker.typed.types.rewind(checkpoint);
        }
        Ok(proven)
    }

    pub(in crate::names::types::declarations::traits) fn prove_captured_declaration_equality(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        (left, right): (TypeId, TypeId),
        proof: &mut regions::Proof,
    ) -> Result<bool> {
        self.requirements.clear();
        self.equalities.clear();
        self.next_witness = Some(proof.declaration_witness_base());
        self.start_quantified_witnesses(1);
        self.witness_mode = WitnessMode::Fresh;
        let (_, equivalent) = self.compare_projection_equation(
            checker,
            source,
            assumptions,
            &mut [left, right],
            (Normalization::Constraint, true),
        )?;
        if !equivalent {
            return Ok(false);
        }
        self.register_region_witnesses(proof, source)?;
        self.require_regions(&checker.typed, source, proof);
        Ok(true)
    }

    pub(in crate::names::types) fn has_region_evidence(&self, witness: NonZeroU32) -> bool {
        !self.requirements.is_empty()
            || !self.equalities.is_empty()
            || self.next_witness != Some(witness)
    }

    pub(in crate::names::types::declarations::traits) fn normalize_header_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        roots: &mut [TypeId],
        (owner, binders, inputs): (DefId, u32, List),
        graph: &mut PredicateTypeGraph,
    ) -> Result<()> {
        self.start_application_normalization();
        self.normalize_constraint_roots_with(
            checker,
            source,
            assumptions,
            roots,
            (Normalization::HeaderInput(owner), &mut graph.0),
        )?;
        if self.requirements.is_empty() && self.equalities.is_empty() {
            return Ok(());
        }
        let mut proof = regions::Proof::default();
        proof.start(binders, 0, &[]);
        proof.assume_input_formation(&checker.typed, inputs, source);
        for &(site, predicate) in &assumptions.implied {
            proof.predicate(&checker.typed, predicate, true, site);
        }
        self.require_regions(&checker.typed, source, &mut proof);
        proof.check_outlives(
            checker.graph,
            source,
            super::super::formation::ARGUMENT_LIFETIME,
        )
    }

    pub(super) fn normalize_constraint_type(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        ty: TypeId,
    ) -> Result<TypeId> {
        let mut roots = [ty];
        self.normalize_constraint_roots(checker, source, assumptions, &mut roots)?;
        Ok(roots[0])
    }

    fn normalize_constraint_roots(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        roots: &mut [TypeId],
    ) -> Result<()> {
        self.normalize_constraint_roots_with(
            checker,
            source,
            assumptions,
            roots,
            (Normalization::Constraint, &mut ConstraintTypes::default()),
        )
    }

    fn normalize_constraint_roots_with(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        roots: &mut [TypeId],
        (mode, graph): (Normalization<'_>, &mut ConstraintTypes),
    ) -> Result<()> {
        // A premise's roots are applied under its binders. Caller equations
        // are rebased past those binders. Selection stays in the premise.
        let (nesting, premise) = match mode {
            Normalization::Conformance { nesting, .. } => (nesting, 0),
            _ => (self.premise_binders, self.premise_binders),
        };
        let mut rebase = matches!(mode, Normalization::Conformance { .. })
            .then(regions::substitute::Substituter::default);
        let callable_scopes = matches!(
            mode,
            Normalization::Constraint
                | Normalization::PendingCondition(..)
                | Normalization::ForwardedOutput(_)
        ) && self.captures_callable_scopes();
        graph.normalize_roots(
            checker,
            source,
            roots,
            NormalizationScope {
                nesting,
                equations: assumptions.has_equations().then_some(assumptions),
                header: match mode {
                    Normalization::HeaderInput(owner) => Some(owner),
                    _ => None,
                },
                written_keys: matches!(mode, Normalization::CallableEquation),
                signature: None,
                callable_scopes,
            },
            &mut |checker, projection, (original, nesting), lexical| {
                let mode = match mode {
                    Normalization::QuantifiedCallableInput(root)
                    | Normalization::ForwardedOutput(root)
                        if root != original =>
                    {
                        Normalization::Constraint
                    }
                    Normalization::PendingCondition(_, Some(root)) if root != original => {
                        Normalization::Constraint
                    }
                    _ => mode,
                };
                // Lexical scopes count only callable binders. Other depths
                // start at the premise's binders.
                let local = if lexical.is_some() {
                    nesting
                } else {
                    nesting.saturating_sub(premise)
                };
                if local != 0 && checker.typed.types.has_regions(projection) {
                    if let Some((scopes, scope)) = lexical
                        && scope != 0
                        && checker
                            .projection_goal(projection)
                            .1
                            .has_concrete_inputs(&checker.typed.types)
                    {
                        return self.normalize_callable_projection(
                            checker,
                            source,
                            assumptions,
                            projection,
                            (scopes, scope),
                        );
                    }
                    if matches!(
                        mode,
                        Normalization::FormedPredicates | Normalization::HeaderInput(_)
                    ) {
                        return Ok(None);
                    }
                    if let Some(rebase) = &mut rebase
                        && let Some([projection]) = super::super::generics::rebase_callable_types(
                            &mut checker.typed.types,
                            rebase,
                            [projection],
                            nesting,
                        )
                    {
                        let result = self.select_constraint_result(
                            checker,
                            source,
                            assumptions,
                            projection,
                            (0, mode),
                        )?;
                        return Ok(result.map(|result| {
                            rebase.reset();
                            rebase.rewrite(&mut checker.typed.types, result, 0, &|region, inner| {
                                match region {
                                    Region::Bound { depth, .. } if depth >= inner => {
                                        regions::substitute::shift(region, nesting)
                                    }
                                    _ => region,
                                }
                            })
                        }));
                    }
                    let signature = rebase.as_ref().map(|_| (assumptions, nesting));
                    return self.normalize_bound_result(checker, source, projection, signature);
                }
                self.select_constraint_result(
                    checker,
                    source,
                    assumptions,
                    projection,
                    (nesting, mode),
                )
            },
        )
    }

    fn captures_callable_scopes(&self) -> bool {
        self.body_condition_mode == Some(true)
            && self.next_witness.is_some()
            && self
                .implementation_conditions
                .as_ref()
                .is_none_or(|work| !work.capture_suspended())
    }

    pub(super) fn select_constraint_result_uncached(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        projection: TypeId,
        (nesting, mode): (u32, Normalization<'_>),
    ) -> Result<Option<TypeId>> {
        let (member, application) = checker.projection_goal(projection);
        if let Some(result) = checker
            .typed
            .types
            .object_associated_result(member, application)
        {
            return Ok(Some(result));
        }
        if let Some(result) = checker.generated_resumable_output(member, application) {
            return Ok(Some(result));
        }
        if checker.async_closure_projection(member, application) {
            let Shape::Projection(_, _, _, arguments) = checker.typed.types.get(projection) else {
                unreachable!()
            };
            let regions = checker.typed.types.arguments.family_arguments(arguments).0;
            return self.async_closure_result(
                (checker, source, &mut Terms::default()),
                assumptions,
                member,
                application,
                regions,
            );
        }
        if checker.is_builtin_call_output(projection) {
            return self.select_call_output(checker, source, assumptions, projection);
        }
        let family = checker.family(member).is_some();
        if family && matches!(mode, Normalization::FormedPredicates) {
            // Formation checks the prerequisite in the declaration's scope.
            return Ok(None);
        }
        if checker.header_readiness.is_some()
            && matches!(checker.typed.types.get(application.subject),
                Shape::Projection(member, ..) if checker.has_written_result_bounds(member))
        {
            // Form the queried member before its subject's contract
            // supplies any further declaration dependencies.
            checker.require_formal_projection(application.definition, member)?;
        }
        if let Some(facts) =
            assumptions.projection_result_facts(checker, source, application.subject)?
            && let Some(result) = facts.equation_result(&checker.typed.types, projection)
        {
            return Ok(Some(result));
        }
        // A forwarding impl can select an associated result whose receiver
        // is a callable object with a quantified equation.
        if let Some(result) = assumptions.object_projection_equation(
            checker,
            source,
            projection,
            application,
            nesting,
        )? {
            return Ok(Some(result));
        }
        if let Some(result) = assumptions.opaque_projection_equation(
            checker,
            source,
            projection,
            application.subject,
            nesting,
        )? {
            return Ok(Some(result));
        }
        let mut terms = Terms::default();
        if let Some(result) = self.with_proven_result(
            checker,
            source,
            (&mut terms, assumptions),
            application.subject,
            |_, checker, _, facts| {
                facts.equation_in_scope(
                    checker,
                    source,
                    projection,
                    (nesting, None),
                    &mut EquationMatchWork::default(),
                )
            },
        )? {
            return Ok(Some(result));
        }
        if matches!(mode, Normalization::ForwardedOutput(_))
            && let Some(result) = self.select_forwarded_call_output(
                checker,
                source,
                assumptions,
                (projection, application),
            )?
        {
            return Ok(Some(result));
        }
        self.select_constraint_member(
            checker,
            source,
            assumptions,
            &mut terms,
            (member, application, family.then_some(projection)),
            mode,
        )
    }

    fn select_constraint_member(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        terms: &mut Terms,
        (member, application, family): (DefId, Application, Option<TypeId>),
        mode: Normalization<'_>,
    ) -> Result<Option<TypeId>> {
        let mut goal = Goal::from_application(&checker.typed.types, application);
        if matches!(mode, Normalization::CallableEquation) {
            goal.origin = Some(GoalOrigin::CallableEquation);
        } else if matches!(mode, Normalization::QuantifiedCallableInput(_)) {
            goal.origin = Some(GoalOrigin::QuantifiedCallableInput);
        }
        let requirements = self.requirements.len();
        let equalities = self.equalities.len();
        let witness = (self.next_witness, self.witness_mode);
        let condition_mark = self.checkpoint_conditions();
        let mut outcome = if family.is_none()
            && matches!(mode, Normalization::Constraint)
            && let Some(evidence) = self.witnessed_member(checker, source, assumptions, application)
        {
            Outcome::Proven(evidence)
        } else {
            self.select(checker, source, terms, assumptions, &goal)?
        };
        if let Normalization::PendingCondition(pending, _) = mode
            && matches!(outcome, Outcome::Partial | Outcome::Deferred)
        {
            pending.set(true);
        }
        // Matching a quantified premise can equate the receiver's
        // inferred borrow with a captured lifetime. Its member equation
        // applies with those same equalities, which remain obligations
        // of the selected proof. Only use this call's new evidence.
        if checker.for_lowir
            && family.is_none()
            && self.equalities.len() > equalities
            && let Outcome::Proven(Evidence::Assumed(matched)) = outcome
            && matched == application
            && assumptions.has_quantified_trait(application.definition)
            && assumptions.has_quantified_equations()
            && !matches!(mode, Normalization::FormedPredicates)
        {
            let projection = checker.typed.types.intern(application.projection(member));
            if let Some(result) = assumptions.forwarded_output_equation(
                checker,
                source,
                projection,
                &mut DispatchEquation::default(),
                &self.equalities[equalities..],
            )? {
                return Ok(Some(result));
            }
        }
        if let Outcome::Proven(Evidence::Assumed(matched)) = outcome
            && matched != application
            && family.is_none()
            && (!matches!(mode, Normalization::FormedPredicates)
                || self.formed_region_requirements(
                    &checker.typed,
                    assumptions,
                    application.subject,
                    (requirements, equalities),
                ))
        {
            // The premise that proves the parent states the member's result
            // for every application it matches: `F: Call<&'b T, Out = X>`
            // gives `<F as Call<&'c T>>::Out` as `X`, where matching has
            // equated 'c with 'b. Matching may also have normalized the
            // premise's argument tuple. The equation is keyed by the written
            // premise.
            let original = checker.typed.types.intern(matched.projection(member));
            if let Some(result) = assumptions.equation_result(&checker.typed.types, original) {
                return Ok(Some(result));
            }
            // A nested opaque operand can supply that premise without
            // installing its equations in the caller's assumption table.
            if checker.for_lowir
                && let Some(facts) =
                    assumptions.opaque_result_facts(checker, source, matched.subject)?
                && let Some(result) = facts.equation_result(&checker.typed.types, original)
            {
                return Ok(Some(result));
            }
        }
        if let Outcome::Proven(Evidence::BuiltinOperator(result)) = outcome {
            return Ok(Some(result));
        }
        if let Outcome::Proven(Evidence::BuiltinIterator { item, cursor }) = outcome {
            return Ok(checker.builtin_iteration_member(member, item, cursor));
        }
        if family.is_none()
            && !matches!(
                mode,
                Normalization::CallableEquation
                    | Normalization::QuantifiedCallableInput(_)
                    | Normalization::ForwardedOutput(_)
            )
            && matches!(outcome, Outcome::Proven(Evidence::Assumed(_)))
            && let Some(evidence) =
                self.select_ground_implementation(checker, source, application)?
        {
            outcome = Outcome::Proven(evidence);
        }
        if let Outcome::Proven(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }) = outcome
            && match family {
                Some(projection) => {
                    self.check_family_inputs(checker, source, (terms, assumptions), projection)?
                }
                None => true,
            }
        {
            // Selection proves the trait, but an open application can
            // still specialize a default associated definition.
            if (!matches!(mode, Normalization::RequiredProjection)
                || checker.closed_trait(application)
                || checker.final_associated_type(member, implementation.owner))
                && (!matches!(mode, Normalization::FormedPredicates)
                    || self.formed_region_requirements(
                        &checker.typed,
                        assumptions,
                        application.subject,
                        (requirements, equalities),
                    )
                    // A projected input of a method can be implied by
                    // the well-formed receiver in either library profile.
                    || checker.for_lowir
                        && self.bound_requirements_hold(
                            checker,
                            source,
                            requirements,
                            equalities,
                            Some(application.subject),
                        )?)
            {
                if let Normalization::ConstantResult(parent) = mode
                    && parent != application
                {
                    checker.typed.traits.results_mut()?.projection_uses.push((
                        source,
                        implementation.owner,
                        lifetimes,
                        arguments,
                    ));
                }
                if let Some(projection) = family {
                    let Shape::Projection(_, _, _, inputs) = checker.typed.types.get(projection)
                    else {
                        unreachable!()
                    };
                    return checker
                        .instantiate_selected_family(
                            source,
                            member,
                            (implementation.owner, arguments, lifetimes),
                            inputs,
                        )
                        .map(Some);
                }
                return checker
                    .selected_associated_result_ordered(
                        source,
                        member,
                        (implementation.owner, arguments, lifetimes),
                        matches!(mode, Normalization::CallableQuantified),
                    )
                    .map(Some);
            }
        }
        if matches!(
            mode,
            Normalization::Conformance {
                restricted: true,
                ..
            }
        ) && matches!(outcome, Outcome::Missing)
        {
            return Err(checker.error(source, projections::MISSING_VALIDATED_IMPLEMENTATION));
        }
        if matches!(mode, Normalization::HeaderInput(_)) {
            if !matches!(outcome, Outcome::Proven(Evidence::Assumed(_))) {
                return Err(checker.error(source, projections::MISSING_IMPLEMENTATION));
            }
        } else {
            // An opaque result supplies no replacement. Keep any
            // equations from that probe out of the enclosing proof.
            self.requirements.truncate(requirements);
            self.equalities.truncate(equalities);
            self.restore_witnesses(witness.0);
            self.witness_mode = witness.1;
            self.finish_condition_candidate(condition_mark, false)?;
        }
        Ok(None)
    }

    pub(super) fn trivial_region_requirements(
        &self,
        requirements: usize,
        equalities: usize,
    ) -> bool {
        // A declaration trace cannot publish a replacement with unresolved
        // region debt. Other roots in this environment can still normalize.
        self.requirements[requirements..].iter().all(|&predicate| {
            matches!(predicate, Predicate::Region(left, right) if left == right || left == Region::Static)
        }) && self.equalities[equalities..].iter().all(|&(left, right)| left == right)
    }

    fn formed_region_requirements(
        &self,
        typed: &TypedCrate,
        assumptions: &Assumptions,
        receiver: TypeId,
        (requirements, equalities): (usize, usize),
    ) -> bool {
        if self.trivial_region_requirements(requirements, equalities) {
            return true;
        }
        if !assumptions.source_body
            || self.equalities[equalities..]
                .iter()
                .any(|(left, right)| left != right)
        {
            return false;
        }
        let mut walk = regions::types::Walk::default();
        self.requirements[requirements..].iter().all(|&required| {
            matches!(required, Predicate::Region(left, right) if left == right || left == Region::Static)
                // A formed predicate already establishes the receiver's
                // well-formedness, including its own implied outlives
                // bounds. A different input still needs independent proof.
                || matches!(required, Predicate::WellFormed(ty)
                    if ty == receiver || walk.formation_is_unconditional(typed, ty))
                || matches!(required, Predicate::Type(..) | Predicate::Region(..))
                    && assumptions.implied.iter().any(|&(_, premise)| premise == required)
        })
    }

    pub(super) fn equate_projection_results(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        left: TypeId,
        right: TypeId,
    ) -> Result<bool> {
        let left = self.normalize_constraint_type(checker, source, assumptions, left)?;
        let right = self.normalize_constraint_type(checker, source, assumptions, right)?;
        self.equate_normalized_results(
            checker,
            source,
            [left, right],
            Relation::Equal,
            &mut Terms::default(),
        )
    }

    pub(super) fn compare_condition_results(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        mut roots: [TypeId; 2],
        complete: bool,
    ) -> Result<Conditions> {
        let pending = Cell::new(false);
        let mode = if complete {
            Normalization::Constraint
        } else {
            Normalization::PendingCondition(&pending, None)
        };
        for root in &mut roots {
            self.normalize_constraint_roots_with(
                checker,
                source,
                assumptions,
                std::slice::from_mut(root),
                (mode, &mut ConstraintTypes::default()),
            )?;
        }
        let equal = self.equate_normalized_results(
            checker,
            source,
            roots,
            Relation::Equal,
            &mut Terms::default(),
        )?;
        Ok(if equal {
            Conditions::Complete
        } else if pending.get() {
            // One of the members depends on a proof that has not settled.
            // Its unreduced projection cannot reject this candidate yet.
            Conditions::Pending
        } else {
            Conditions::Rejected(None)
        })
    }

    pub(super) fn equate_quantified_callable_result(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        [left, right]: [TypeId; 2],
    ) -> Result<bool> {
        self.compare_projection_equation(
            checker,
            source,
            assumptions,
            &mut [left, right],
            (Normalization::QuantifiedCallableInput(left), false),
        )
        .map(|(_, matches)| matches)
    }

    fn equate_normalized_results(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        [left, right]: [TypeId; 2],
        relation: Relation,
        terms: &mut Terms,
    ) -> Result<bool> {
        let types = &checker.typed.types;
        match terms.relate(types, left.into(), right.into(), relation, true) {
            Ok(()) => {
                self.equalities.extend(terms.region_pairs.iter().copied());
                Ok(true)
            }
            Err(Failure::Budget) => Err(checker.error(source, Failure::Budget.message())),
            Err(_) => Ok(false),
        }
    }
}
