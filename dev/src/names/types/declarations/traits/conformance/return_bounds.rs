use super::{
    Argument, Checker, Conformance, DefId, Dispatch, HashSet, Implementation, LIFETIME, List,
    Missing, NonZeroU32, Predicate, Region, Result, STRONGER, Shape, Site, Substitute, Terms,
    TraitProof, TypeEnvironment, TypeId, Types, regions,
};
use crate::names::types::FactResult;
use crate::names::types::declarations::opaque::OpaqueOverride;
use crate::names::types::store::OpaqueId;
use crate::source::output_index;

impl Conformance {
    pub(super) fn check_opaque_method(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        method: Dispatch,
        source: Site,
        (expected, actual, universals): (TypeId, TypeId, u32),
        (solver, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        let public_regions = checker
            .typed
            .types
            .region_lists
            .intern(&self.opened_regions);
        let parent_regions =
            checker.typed.traits.schemas[&implementation.application.definition].lifetimes;
        let scope = universals + late_count(&self.expected_regions)?;
        if scope != universals + late_count(&self.actual_regions)? {
            return Err(checker.error(source, LIFETIME));
        }
        terms.reset();
        if checker.inspect_generics && scope != universals {
            // Compare the override's local inference application before
            // replacing its late lifetimes with the shared rigid lifetimes.
            let mut next = 0;
            self.opened_regions.clear();
            self.opened_regions
                .extend(self.actual_regions.iter().map(|&region| {
                    if region != Region::Erased {
                        return region;
                    }
                    next += 1;
                    Region::Pending(NonZeroU32::new(next).unwrap())
                }));
            Self::selected_type_substitution(&self.selected_arguments, checker, terms, source)
                .with_reversed_tuples(true)
                .open_call(
                    actual,
                    &self.opened_regions,
                    (false, false),
                    &mut self.signature_substitution,
                )?;
        }
        open_method_regions(&self.actual_regions, universals, &mut self.opened_regions);
        let actual =
            Self::selected_type_substitution(&self.selected_arguments, checker, terms, source)
                .open_call(
                    actual,
                    &self.opened_regions,
                    (false, false),
                    &mut self.signature_substitution,
                )?
                .resolved_type()?;
        let types = &checker.typed.types;
        let (_, actual_result) = inputs_result(types, actual);
        let (_, expected_result) = inputs_result(types, expected);
        let pairs = opaque_pairs(
            checker,
            source,
            method.declaration,
            expected_result,
            actual_result,
        )?;

        // Substitute only the existential positions when comparing the rest of the signature.
        let replacements: Vec<_> = pairs
            .iter()
            .map(|&(id, _, ty)| (id.index, ty.into()))
            .collect();
        let types = &mut checker.typed.types;
        let comparison = Substitute::new(types, terms, checker.graph, source, |_| None)
            .with_opaque_results(&replacements)
            .apply_reusing(expected, &mut self.signature_substitution)?
            .resolved_type()?;
        let mut proof_started = false;
        let [actual, comparison] = Self::compare_signature_shapes(
            checker,
            source,
            terms,
            ([actual, comparison], false),
            |checker, roots| {
                self.start_proof(checker, implementation, method, source, proof, scope)?;
                proof_started = true;
                self.normalize_comparison(checker, implementation, source, roots, (solver, proof))
            },
        )?;
        let (actual_inputs, actual_result) = inputs_result(&checker.typed.types, actual);
        let (expected_inputs, comparison_result) = inputs_result(&checker.typed.types, comparison);
        if !proof_started {
            self.start_proof(checker, implementation, method, source, proof, scope)?;
        }
        for (&actual, &expected) in checker
            .typed
            .types
            .lists
            .get(actual_inputs)
            .iter()
            .zip(checker.typed.types.lists.get(expected_inputs))
        {
            proof.well_formed(&checker.typed, expected, true, source);
            proof.compare_with_free(&checker.typed, expected, actual, source, None);
        }
        proof.well_formed(&checker.typed, actual_result, false, source);
        proof.compare_with_free(
            &checker.typed,
            actual_result,
            comparison_result,
            source,
            None,
        );
        let mut walk = regions::types::Walk::default();
        for &(id, application, result) in &pairs {
            let types = &checker.typed.types;
            let Shape::Opaque(_, _, captured, _) = types.get(application) else {
                unreachable!()
            };
            let declared = checker
                .typed
                .opaque_returns
                .as_ref()
                .ok_or(Missing("opaque return table"))?
                .get(id);
            if declared.region_map.is_some() {
                let captured = types.region_lists.get(captured);
                let free = &walk.summary(&checker.typed, result).free;
                if free.iter().any(|region| {
                    matches!(*region, Region::Bound { depth: 0, index } if index >= implementation.universals)
                        && !captured.contains(region)
                }) {
                    return Err(checker.error(source, "implementation result captures a lifetime excluded by the trait"));
                }
                if walk.exhausted {
                    return Err(checker.error(source, "opaque capture proof work budget exhausted"));
                }
            }
            self.check_opaque_bounds(checker, source, application, result, (solver, terms, proof))?;
        }
        self.check_requirements(
            checker,
            implementation,
            method,
            source,
            (solver, terms, proof),
        )?;
        let overrides = &mut checker
            .typed
            .opaque_returns
            .as_mut()
            .ok_or(Missing("opaque return table"))?
            .overrides;
        for (id, _, result) in pairs {
            overrides.insert(
                (implementation.owner, id.index),
                OpaqueOverride {
                    template: result,
                    parent_regions,
                    regions: public_regions,
                },
            );
        }
        Ok(())
    }

    fn check_opaque_bounds(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        application: TypeId,
        result: TypeId,
        (solver, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        if matches!(checker.typed.types.get(result), Shape::Opaque(..)) {
            let first = self.assumptions.implied.len();
            self.assumptions
                .extend_opaque_contract(checker, source, result)?;
            for &(site, predicate) in &self.assumptions.implied[first..] {
                proof.predicate(&checker.typed, predicate, true, site);
            }
        }
        let predicates = checker.opaque_override_predicates(source, application, result)?;
        let Shape::Opaque(id, ..) = checker.typed.types.get(application) else {
            unreachable!()
        };
        let quantified_family = checker
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id)
            .quantified_family;
        if !quantified_family {
            for (_, predicate) in predicates {
                self.check_opaque_bound(checker, source, predicate, (solver, terms, proof))?;
            }
            return Ok(());
        }
        let mut next = 0;
        let mut group_index = 0;
        while let Some(&(_, predicate)) = predicates.get(next) {
            next += 1;
            if let Predicate::ForAll(_) = predicate {
                let group = checker
                    .typed
                    .opaque_returns
                    .as_ref()
                    .ok_or(Missing("opaque return table"))?
                    .quantified_group(id, group_index)?;
                group_index += 1;
                let group = &predicates[group];
                next += group.len() - 1;
                if group.iter().any(|&(_, predicate)| {
                    let Predicate::ForAll(clause) = predicate else { unreachable!() };
                    matches!(checker.typed.quantified(clause).predicate, Predicate::ProjectionEq(left, _)
                        if checker.family(checker.projection_goal(left).0).is_some())
                }) {
                    self.check_opaque_family_bounds(checker, source, group, (solver, terms, proof))?;
                    continue;
                }
                for &(_, predicate) in group {
                    if !solver.prove_type_requirement(
                        checker,
                        source,
                        terms,
                        &self.assumptions,
                        predicate,
                        proof,
                    )? {
                        return Err(checker.error(source, STRONGER));
                    }
                }
                continue;
            }
            self.check_opaque_bound(checker, source, predicate, (solver, terms, proof))?;
        }
        Ok(())
    }

    fn check_opaque_bound(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        predicate: Predicate,
        (solver, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        match predicate {
            Predicate::Trait(_) | Predicate::ProjectionEq(..) | Predicate::ForAll(_) => {
                if !solver.prove_type_requirement(
                    checker,
                    source,
                    terms,
                    &self.assumptions,
                    predicate,
                    proof,
                )? {
                    return Err(checker.error(source, STRONGER));
                }
            }
            Predicate::Capability(ty, cap, _) if cap.holds(&checker.typed.types, ty) => {}
            _ => proof.predicate(&checker.typed, predicate, false, source),
        }
        Ok(())
    }

    fn check_opaque_family_bounds(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        group: &[(Site, Predicate)],
        (solver, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        let opening = |checker: &Checker<'_>, predicate| {
            let Predicate::ForAll(id) = predicate else {
                unreachable!()
            };
            checker.typed.quantified(id)
        };
        let regions = opening(checker, group[0].1).regions;
        self.opened_regions.clear();
        self.opened_regions
            .extend((0..regions).map(|_| proof.open_projection_binder()));
        for &(_, predicate) in group {
            let clause = opening(checker, predicate);
            debug_assert_eq!(clause.regions, regions);
            if checker.inspect_generics
                && let Predicate::ProjectionEq(left, _) = clause.predicate
                && checker.family(checker.projection_goal(left).0).is_some()
                && self.compare_opaque_family_bound(checker, source, clause, (solver, proof))?
            {
                continue;
            }
            if !solver.prove_opened_quantified_requirement(
                checker,
                source,
                terms,
                &self.assumptions,
                (clause, &self.opened_regions),
                proof,
            )? {
                return Err(checker.error(source, STRONGER));
            }
        }
        Ok(())
    }

    fn compare_opaque_family_bound(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        clause: regions::quantified::Clause,
        (solver, proof): (&mut TraitProof, &mut regions::Proof),
    ) -> Result<bool> {
        let Predicate::ProjectionEq(left, _) = clause.predicate else {
            unreachable!()
        };
        let (_, application) = checker.projection_goal(left);
        if !matches!(
            checker.typed.types.get(application.subject),
            Shape::Opaque(..)
        ) {
            return Ok(false);
        }
        let substitute = &mut self.substitutions;
        let Predicate::ProjectionEq(left, expected) =
            clause.open(&mut checker.typed.types, substitute, &self.opened_regions)
        else {
            unreachable!()
        };
        let equation = self.opaque_family_equation.get_or_insert_with(Box::default);
        let Some(actual) = self
            .assumptions
            .dispatch_equation(checker, source, left, equation)?
        else {
            return Ok(false);
        };
        let Some((selected, [Some(binding)])) = equation.selected() else {
            return Ok(false);
        };
        let binding = *binding;
        if !self.opened_regions.contains(&binding) {
            return Ok(false);
        }
        clause.static_instance(&mut checker.typed.types, substitute, &[]);
        let mut alias = binding;
        // Keep the proof's premise, match and result regions distinct from
        // the universal opened for the caller's whole trait-bound group.
        for _ in 0..3 {
            alias = proof.alias_quantified_region(&checker.typed, source, alias);
        }
        selected.open(&mut checker.typed.types, substitute, &[alias]);
        if !solver.prove_projection_equality(
            checker,
            source,
            &self.assumptions,
            (actual, expected),
            proof,
        )? {
            return Err(checker.error(source, STRONGER));
        }
        Ok(true)
    }
}

fn inputs_result(types: &Types, signature: TypeId) -> (List, TypeId) {
    let Shape::Function {
        parameters, result, ..
    } = types.get(signature)
    else {
        unreachable!()
    };
    (parameters, result)
}

pub(super) fn open_declared_signature(
    environment: &mut TypeEnvironment<'_, '_, '_>,
    expected: TypeId,
    universals: u32,
    (regions, opened): (&[Region], &mut Vec<Region>),
    scratch: &mut super::super::super::generics::substitute::Scratch,
) -> Result<TypeId> {
    // Form the public application before checking its override.
    open_method_regions(regions, universals, opened);
    let inspect = environment.checker.inspect_generics;
    let closed_signature = matches!(
        environment.checker.typed.types.get(expected),
        Shape::Function { binders: 0, .. },
    );
    let substitute = environment
        .type_substitution()
        .with_reversed_tuples(inspect);
    let expected = if inspect && closed_signature {
        // With no callable binder, inserted Self is already in the
        // comparison scope shared with the impl signature.
        substitute.open_call(expected, opened, (false, false), scratch)?
    } else {
        substitute.specialize_early_signature(expected, opened, (0, false), scratch)?
    };
    Ok(expected.resolved_type()?)
}

pub(super) fn open_method_regions(regions: &[Region], universals: u32, opened: &mut Vec<Region>) {
    let mut next = universals;
    opened.clear();
    opened.extend(regions.iter().map(|&region| {
        if region != Region::Erased {
            return region;
        }
        let index = next;
        next += 1;
        Region::Bound { depth: 0, index }
    }));
}

fn late_count(regions: &[Region]) -> FactResult<u32> {
    output_index(
        regions
            .iter()
            .filter(|&&region| region == Region::Erased)
            .count(),
    )
}

fn opaque_pairs(
    checker: &mut Checker<'_>,
    source: Site,
    owner: DefId,
    expected: TypeId,
    actual: TypeId,
) -> Result<Vec<(OpaqueId, TypeId, TypeId)>> {
    let mut pairs = Vec::new();
    let mut pending = vec![(expected, actual)];
    let mut seen = HashSet::default();
    while let Some((expected, actual)) = pending.pop() {
        if !seen.insert((expected, actual)) {
            continue;
        }
        checker.spend_trait_work(source)?;
        let types = &checker.typed.types;
        match (types.get(expected), types.get(actual)) {
            (Shape::Opaque(id, ..), _) if id.owner == owner => pairs.push((id, expected, actual)),
            (Shape::Tuple(expected), Shape::Tuple(actual)) => {
                pending.extend(
                    types
                        .lists
                        .get(expected)
                        .iter()
                        .copied()
                        .zip(types.lists.get(actual).iter().copied()),
                );
            }
            (Shape::Aggregate(_, _, _, expected), Shape::Aggregate(_, _, _, actual)) => {
                pending.extend(
                    types
                        .arguments
                        .get(expected)
                        .iter()
                        .zip(types.arguments.get(actual))
                        .filter_map(|pair| {
                            let (Argument::Type(expected), Argument::Type(actual)) = pair else {
                                return None;
                            };
                            Some((expected.concrete().unwrap(), actual.concrete().unwrap()))
                        }),
                );
            }
            (Shape::Reference(_, _, expected), Shape::Reference(_, _, actual))
            | (Shape::Pointer(_, expected), Shape::Pointer(_, actual))
            | (Shape::Slice(expected), Shape::Slice(actual))
            | (Shape::Array(expected, _), Shape::Array(actual, _))
            | (Shape::DependentArray(expected, _), Shape::DependentArray(actual, _)) => {
                pending.push((expected, actual));
            }
            _ => {}
        }
    }
    pairs.sort_unstable_by_key(|&(id, _, _)| id.index);
    Ok(pairs)
}
