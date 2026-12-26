use super::super::generics::{rebase_callable_types, substitute::LexicalScopes};
use super::constraints::Normalization;
use super::{
    Application, Argument, Assumptions, CapabilityFailure, Checker, ConditionSite, Conditions,
    DefId, HashMap, List, Missing, NonZeroU32, Predicate, PredicateTypeGraph, Region, Result,
    Shape, Site, Substitute, Terms, TraitProof, TypeId, TypedCrate, Types, regions,
};
use crate::names::types::FactResult;
use crate::names::types::regions::{
    DispatchProof,
    quantified::{Clause, Id, rewrite},
    scoped_proofs::{
        Allocation, BinderGroups, ConditionEffects, ConditionLayout, EffectPosition, Position,
    },
    substitute::WitnessRebase,
};
use crate::source::output_index;

use crate::names::types::declarations::traits::ProofContext;

#[derive(Default)]
pub(super) struct ImplementationConditions {
    groups: BinderGroups,
    allocations: Vec<Allocation>,
    effects: Vec<ConditionEffects>,
    specialized: Vec<Clause>,
    substitute: regions::substitute::Substituter,
    specialization: super::super::generics::substitute::Scratch,
    pub(super) normalization: Option<Box<PredicateTypeGraph>>,
    active_scope: u32,
    checks: Vec<ConditionCheck>,
    active_check: Option<NonZeroU32>,
    cursor: Option<EffectPosition>,
    suspended: bool,
    untracked_binder: bool,
    unopened_scopes: Vec<u32>,
    callable_rebase: WitnessRebase,
}

#[derive(Default)]
pub(super) struct ConditionFrame {
    first: Option<NonZeroU32>,
    arities: HashMap<u32, u32>,
}

impl ConditionFrame {
    fn scope(
        &mut self,
        groups: &mut BinderGroups,
        parent: u32,
        first: u32,
        regions: u32,
    ) -> FactResult<(u32, bool)> {
        if let Some(scope) = self.first
            && groups.groups[scope.get() as usize - 1].universals == regions
        {
            return Ok((scope.get(), false));
        }
        if let Some(&scope) = self.arities.get(&regions) {
            return Ok((scope, false));
        }
        let scope = groups.append(first, regions, parent)?;
        if self.first.is_some() {
            self.arities.insert(regions, scope);
        } else {
            self.first = NonZeroU32::new(scope);
        }
        Ok((scope, true))
    }
}

#[derive(Clone, Copy)]
struct ConditionCheck {
    scope: u32,
    first: Option<NonZeroU32>,
    last: Option<NonZeroU32>,
}

pub(super) struct ConditionCheckpoint {
    cursor: Option<EffectPosition>,
    check: Option<(NonZeroU32, ConditionCheck)>,
    groups: usize,
    allocations: usize,
    effects: usize,
    checks: usize,
    specialized: usize,
    untracked_binder: bool,
}

impl ImplementationConditions {
    pub(super) fn in_scope(&self) -> bool {
        self.active_scope != 0 && !self.suspended
    }

    pub(super) fn capture_suspended(&self) -> bool {
        self.suspended
    }

    pub(super) fn clear(&mut self) {
        self.groups.clear();
        self.allocations.clear();
        self.effects.clear();
        self.specialized.clear();
        self.active_scope = 0;
        self.checks.clear();
        self.active_check = None;
        self.cursor = None;
        self.suspended = false;
        self.untracked_binder = false;
    }

    pub(super) fn rewind_allocations(&mut self, end: Option<NonZeroU32>) {
        let end = end.map_or(0, NonZeroU32::get);
        while self
            .allocations
            .last()
            .is_some_and(|block| block.first >= end)
        {
            self.allocations.pop();
        }
        if let Some(block) = self.allocations.last_mut() {
            block.end = block.end.min(end);
        }
    }

    fn flush(&mut self, end: EffectPosition) -> FactResult<()> {
        let start = self.cursor.replace(end).unwrap_or(end);
        let Some(check) = self.active_check else {
            return Ok(());
        };
        if start == end {
            return Ok(());
        }
        debug_assert!(start.facts <= end.facts && start.requirements <= end.requirements);
        self.effects.push(ConditionEffects {
            start,
            end,
            next: None,
        });
        let id = NonZeroU32::new(crate::source::output_index(self.effects.len())?);
        let check = &mut self.checks[check.get() as usize - 1];
        if let Some(last) = check.last {
            self.effects[last.get() as usize - 1].next = id;
        } else {
            check.first = id;
        }
        check.last = id;

        Ok(())
    }

    fn mark(&self) -> ConditionCheckpoint {
        ConditionCheckpoint {
            cursor: self.cursor,
            check: self
                .active_check
                .map(|id| (id, self.checks[id.get() as usize - 1])),
            groups: self.groups.groups.len(),
            allocations: self.allocations.len(),
            effects: self.effects.len(),
            checks: self.checks.len(),
            specialized: self.specialized.len(),
            untracked_binder: self.untracked_binder,
        }
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "restoring conditions consumes the saved cursor and truncation points so they cannot be replayed"
    )]
    fn restore(&mut self, checkpoint: ConditionCheckpoint) {
        self.cursor = checkpoint.cursor;
        self.groups.groups.truncate(checkpoint.groups);
        self.allocations.truncate(checkpoint.allocations);
        self.effects.truncate(checkpoint.effects);
        self.checks.truncate(checkpoint.checks);
        self.specialized.truncate(checkpoint.specialized);
        self.untracked_binder = checkpoint.untracked_binder;
        if let Some((id, check)) = checkpoint.check {
            self.checks[id.get() as usize - 1] = check;
            if let Some(last) = check.last {
                self.effects[last.get() as usize - 1].next = None;
            }
        }
    }

    fn finish_groups(&mut self) {
        // Clause checks are entered in source order. Keep each check's
        // own comparisons together and restore the scope in reverse order.
        for check in &self.checks {
            if let Some(last) = check.last {
                let group = &mut self.groups.groups[check.scope as usize - 1];
                self.effects[last.get() as usize - 1].next = group.first_effect;
                group.first_effect = check.first;
            }
        }
    }
}

impl TraitProof {
    pub(super) fn normalize_callable_projection(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        projection: TypeId,
        (scopes, lexical): (&mut LexicalScopes, u32),
    ) -> Result<Option<TypeId>> {
        let start = self.condition_position()?;
        let work = self
            .implementation_conditions
            .get_or_insert_with(Box::default);
        let parent = (work.active_scope, work.active_check);
        let original_depth = self
            .quantified_witnesses
            .as_ref()
            .map_or(0, |witnesses| witnesses.depth);
        let scope = self.open_callable_scopes(checker, source, scopes, lexical)?;
        let work = self
            .implementation_conditions
            .as_mut()
            .ok_or(Missing("implementation conditions"))?;
        work.flush(start)?;
        work.active_scope = scope;
        work.checks.push(ConditionCheck {
            scope,
            first: None,
            last: None,
        });
        work.active_check = NonZeroU32::new(u32::try_from(work.checks.len())?);
        self.quantified_witnesses
            .as_mut()
            .ok_or(Missing("quantified witnesses"))?
            .depth = work.groups.groups[scope as usize - 1].depth;

        let depth = scopes.get(lexical).depth;
        let types = &mut checker.typed.types;
        // A projection that captures an enclosing binder keeps a template
        // with its unused inner binder coordinates removed.
        let mut template = projection;
        for _ in 1..depth {
            let Some([rebased]) = rebase_callable_types(types, &mut work.substitute, [template], 1)
            else {
                break;
            };
            if rebased == template {
                break;
            }
            template = rebased;
        }
        work.substitute.reset();
        let groups = &work.groups.groups;
        let opened = work
            .substitute
            .rewrite(types, projection, 0, &|region, inner| {
                let Region::Bound {
                    depth: owner,
                    index,
                } = region
                else {
                    return region;
                };
                if owner < inner {
                    return region;
                }
                if owner >= inner + depth {
                    return Region::Bound {
                        depth: owner - depth,
                        index,
                    };
                }
                let mut enclosing = lexical;
                for _ in 0..owner - inner {
                    enclosing = scopes.get(enclosing).parent;
                }
                let group = groups[scopes.get(enclosing).proof as usize - 1];
                debug_assert!(index < group.universals);
                Region::Pending(crate::arena_index::advance(group.first, index))
            });
        let first = self.next_witness.ok_or(Missing("next witness index"))?;
        let equalities = self.equalities.len();
        let result = self.select_constraint_result(
            checker,
            source,
            assumptions,
            opened,
            (0, Normalization::Constraint),
        );
        let end = self.condition_position()?;
        let work = self
            .implementation_conditions
            .as_mut()
            .ok_or(Missing("implementation conditions"))?;
        work.flush(end)?;
        (work.active_scope, work.active_check) = parent;
        self.quantified_witnesses
            .as_mut()
            .ok_or(Missing("quantified witnesses"))?
            .depth = original_depth;
        Ok(result?.map(|result| {
            work.callable_rebase
                .prepare(first, self.equalities[equalities..].iter().copied());
            let groups = &work.groups.groups;
            work.callable_rebase.rewrite_type_with(
                &mut checker.typed.types,
                result,
                &|region, inner| {
                    if let Region::Pending(id) = region {
                        let mut path = lexical;
                        let mut owner = inner;
                        while path != 0 {
                            let local = scopes.get(path);
                            let group = groups[local.proof as usize - 1];
                            if let Some(index) = id
                                .get()
                                .checked_sub(group.first.get())
                                .filter(|&index| index < group.universals)
                            {
                                return Region::Bound {
                                    depth: owner,
                                    index,
                                };
                            }
                            path = local.parent;
                            owner += 1;
                        }
                    }
                    match region {
                        Region::Bound {
                            depth: owner,
                            index,
                        } if owner >= inner => Region::Bound {
                            depth: owner + depth,
                            index,
                        },
                        _ => region,
                    }
                },
            )
        }))
    }

    fn open_callable_scopes(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        scopes: &mut LexicalScopes,
        lexical: u32,
    ) -> Result<u32> {
        let work = self
            .implementation_conditions
            .as_mut()
            .ok_or(Missing("implementation conditions"))?;
        let mut path = lexical;
        while path != 0 && scopes.get(path).proof == 0 {
            work.unopened_scopes.push(path);
            path = scopes.get(path).parent;
        }
        let mut parent = if path == 0 {
            work.active_scope
        } else {
            scopes.get(path).proof
        };
        while let Some(path) = self
            .implementation_conditions
            .as_mut()
            .ok_or(Missing("implementation conditions"))?
            .unopened_scopes
            .pop()
        {
            let first = self
                .next_witness
                .ok_or(Missing("next witness index"))?
                .get();
            let work = self
                .implementation_conditions
                .as_mut()
                .ok_or(Missing("implementation conditions"))?;
            let binders = scopes.get(path).binders;
            parent = work.groups.append(first, binders, parent)?;
            scopes.set_proof(path, parent);
            let depth = work.groups.groups[parent as usize - 1].depth;
            self.quantified_witnesses
                .get_or_insert_with(Box::default)
                .depth = depth - 1;
            if binders != 0 {
                self.enter_quantified_witnesses(checker, source, binders)?;
                let end = self
                    .next_witness
                    .ok_or(Missing("next witness index"))?
                    .get();
                self.implementation_conditions
                    .as_mut()
                    .ok_or(Missing("implementation conditions"))?
                    .allocations
                    .push(Allocation {
                        scope: parent,
                        first,
                        end,
                    });
            }
        }
        Ok(parent)
    }

    pub(super) fn retains_implementation_condition(&self) -> bool {
        self.body_condition_mode == Some(true)
            && self.next_witness.is_some()
            && self
                .implementation_conditions
                .as_ref()
                .is_some_and(|work| work.in_scope())
    }

    pub(super) fn checkpoint_conditions(&self) -> Option<ConditionCheckpoint> {
        self.implementation_conditions
            .as_ref()
            .filter(|work| work.in_scope())
            .map(|work| work.mark())
    }

    pub(super) fn suspend_condition_capture(&mut self) -> FactResult<()> {
        self.implementation_conditions
            .as_mut()
            .ok_or(Missing("implementation condition state"))?
            .suspended = true;
        Ok(())
    }

    pub(super) fn finish_condition_candidate(
        &mut self,
        mark: Option<ConditionCheckpoint>,
        retain: bool,
    ) -> FactResult<()> {
        if let Some(mark) = mark {
            let work = self
                .implementation_conditions
                .as_mut()
                .ok_or(Missing("implementation condition state"))?;
            work.suspended = false;
            if !retain {
                work.restore(mark);
            }
        }
        Ok(())
    }

    pub(super) fn mark_condition_order(&mut self) -> FactResult<Option<u32>> {
        if !self.retains_implementation_condition() {
            return Ok(None);
        }
        let end = self.condition_position()?;
        let Some(work) = self.implementation_conditions.as_mut() else {
            return Ok(None);
        };
        work.flush(end)?;
        let Some(check) = work.active_check else {
            return Ok(None);
        };
        Ok(Some(
            work.checks[check.get() as usize - 1]
                .last
                .map_or(0, NonZeroU32::get),
        ))
    }

    pub(super) fn move_condition_inputs_after_comparison(
        &mut self,
        start: u32,
        inputs: u32,
    ) -> FactResult<()> {
        let end = self.condition_position()?;
        let work = self
            .implementation_conditions
            .as_mut()
            .ok_or(Missing("implementation condition state"))?;
        work.flush(end)?;
        if start == inputs {
            return Ok(());
        }
        let check = &mut work.checks[work
            .active_check
            .ok_or(Missing("active condition check"))?
            .get() as usize
            - 1];
        let last_input = (inputs - 1) as usize;
        let Some(first_comparison) = work.effects[last_input].next.take() else {
            return Ok(());
        };
        let first = NonZeroU32::new(start).map_or(&mut check.first, |id| {
            &mut work.effects[id.get() as usize - 1].next
        });
        let first_input = first.replace(first_comparison);
        work.effects[check.last.ok_or(Missing("condition group tail"))?.get() as usize - 1].next =
            first_input;
        check.last = NonZeroU32::new(inputs);
        Ok(())
    }

    pub(super) fn record_condition_allocation(
        &mut self,
        first: Option<NonZeroU32>,
    ) -> FactResult<()> {
        if let (Some(first), Some(end)) = (first, self.next_witness)
            && first < end
            && self.retains_implementation_condition()
        {
            let work = self
                .implementation_conditions
                .as_mut()
                .ok_or(Missing("implementation condition state"))?;
            work.allocations.push(Allocation {
                scope: work.active_scope,
                first: first.get(),
                end: end.get(),
            });
        }
        Ok(())
    }

    pub(super) fn check_grouped_condition(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        id: Id,
        (environment, frame): ((DefId, &[Region], &[Argument]), &mut ConditionFrame),
    ) -> Result<Conditions> {
        let mut clause = checker.typed.quantified(id);
        let Some(first) = self.next_witness.filter(|_| clause.regions != 0) else {
            return self.check_quantified_condition(
                checker,
                source,
                terms,
                assumptions,
                id,
                environment,
            );
        };
        let (owner, captures, arguments) = environment;
        let inspect = self.body_condition_mode == Some(true);
        let start = self.condition_position()?;
        let work = self
            .implementation_conditions
            .get_or_insert_with(Box::default);
        clause.substitute_outer(&mut checker.typed.types, &mut work.substitute, captures);
        clause.predicate = Substitute::new(
            &mut checker.typed.types,
            terms,
            checker.graph,
            source,
            |def| checker.generics.argument(owner, arguments, def),
        )
        .reuse(&mut work.specialization, |substitute| {
            substitute.apply_quantified_predicate(clause.predicate)
        })?;
        let parent_scope = work.active_scope;
        let (scope, opening) =
            frame.scope(&mut work.groups, parent_scope, first.get(), clause.regions)?;
        let parent_check = work.active_check;
        if inspect {
            work.flush(start)?;
            work.checks.push(ConditionCheck {
                scope,
                first: None,
                last: None,
            });
            work.active_check = NonZeroU32::new(u32::try_from(work.checks.len())?);
            work.specialized.push(clause);
        }
        work.active_scope = scope;
        let result =
            self.check_condition_in_scope(checker, source, terms, assumptions, clause, opening);
        let end = self.condition_position()?;
        let work = self
            .implementation_conditions
            .as_mut()
            .ok_or(Missing("implementation conditions"))?;
        if inspect {
            work.flush(end)?;
            work.active_check = parent_check;
        }
        work.active_scope = parent_scope;
        result
    }

    pub(super) fn check_condition_clause(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        id: Id,
        environment: (DefId, &[Region], &[Argument]),
        (condition_site, frame): (&mut ConditionSite<'_>, &mut Option<ConditionFrame>),
    ) -> Result<Conditions> {
        let checkpoint = (self.next_witness, self.equalities.len());
        if let ConditionSite::InherentReceiver {
            proof,
            callable,
            published,
        } = condition_site
            && let Some(result) = self.check_callable_lookup_condition(
                (checker, source, terms),
                assumptions,
                id,
                environment,
                callable,
            )?
        {
            **published = true;
            let clause = checker.typed.quantified(id);
            if matches!(clause.predicate, Predicate::ProjectionEq(..))
                && !self.callable_lookup_regions_satisfiable(
                    checker,
                    source,
                    proof,
                    (
                        checkpoint.0.ok_or(Missing("condition proof checkpoint"))?,
                        checkpoint.1,
                    ),
                )?
            {
                return Ok(Conditions::RegionMismatch);
            }
            Ok(result)
        } else if matches!(
            condition_site,
            ConditionSite::Implementation { grouped: true, .. }
        ) {
            let frame = frame.get_or_insert_with(ConditionFrame::default);
            self.check_grouped_condition(
                checker,
                source,
                terms,
                assumptions,
                id,
                (environment, frame),
            )
        } else {
            self.check_quantified_condition(checker, source, terms, assumptions, id, environment)
        }
    }

    fn check_condition_in_scope(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        clause: Clause,
        opening: bool,
    ) -> Result<Conditions> {
        if opening {
            let first = self.next_witness;
            self.enter_quantified_witnesses(checker, source, clause.regions)?;
            self.record_condition_allocation(first)?;
        } else {
            self.quantified_witnesses
                .as_mut()
                .ok_or(Missing("quantified witnesses"))?
                .depth += 1;
        }
        let work = self
            .implementation_conditions
            .as_mut()
            .ok_or(Missing("implementation conditions"))?;
        let group = work.groups.groups[work.active_scope as usize - 1];
        let predicate = clause.open(
            &mut checker.typed.types,
            &mut work.substitute,
            work.groups.lifetimes(work.active_scope),
        );
        if self.body_condition_mode == Some(true)
            && matches!(predicate, Predicate::Trait(application) if application.contains_projection(&checker.typed.types))
        {
            rewrite(
                &mut checker.typed.types,
                &mut work.substitute,
                predicate,
                &|region, _| match region {
                    Region::Pending(id)
                        if id.get().wrapping_sub(group.first.get()) < group.universals =>
                    {
                        Region::Static
                    }
                    _ => region,
                },
            );
        }
        let result = if assumptions.assumes_quantified_outlives(&checker.typed, clause) {
            Ok(Conditions::Complete)
        } else {
            self.check_condition(
                checker,
                source,
                terms,
                assumptions,
                predicate,
                clause.regions != 0,
            )
        };
        self.quantified_witnesses
            .as_mut()
            .ok_or(Missing("quantified witnesses"))?
            .depth -= 1;
        result
    }

    fn condition_position(&self) -> FactResult<EffectPosition> {
        Ok(EffectPosition {
            facts: crate::source::output_index(self.equalities.len())?,
            requirements: crate::source::output_index(self.requirements.len())?,
        })
    }

    pub(in crate::names::types::declarations::traits) fn object_slot_capability(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        ty: TypeId,
        capability: regions::Capability,
    ) -> Result<bool> {
        let result =
            self.check_capabilities(checker, source, &Assumptions::default(), ty, |types, ty| {
                (!capability.holds(types, ty)).then_some(capability)
            })?;
        Ok(matches!(result, Conditions::Complete))
    }

    pub(super) fn check_capabilities(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        ty: TypeId,
        missing: impl Fn(&Types, TypeId) -> Option<regions::Capability>,
    ) -> Result<Conditions> {
        let concrete_storage = checker.for_lowir
            && checker.status.aggregate_properties_ready
            && !checker.typed.types.has_parameters(ty)
            && matches!(
                checker.typed.types.get(ty),
                Shape::Aggregate(..) | Shape::Tuple(_)
            );
        let ready = if concrete_storage {
            checker
                .with_demanded_storage(|checker| checker.require_storage_properties(source, ty))?
        } else {
            checker.require_storage_properties(source, ty)?
        };
        let initial = if ready {
            match missing(&checker.typed.types, ty) {
                None if early_unsized_tail(checker, source, assumptions, ty)? => {
                    Some(regions::Capability::Sized)
                }
                None => return Ok(Conditions::Complete),
                Some(capability) => Some(capability),
            }
        } else {
            None
        };
        let projected = checker.typed.types.contains_projection(ty);
        let rejected = |capability: Option<_>| {
            Conditions::Rejected(capability.map(|capability| CapabilityFailure {
                capability,
                projected,
            }))
        };
        if !projected {
            return Ok(rejected(initial));
        }
        let normalized = self.normalize_constraint_type(checker, source, assumptions, ty)?;
        if !checker.require_storage_properties(source, normalized)? {
            return Ok(rejected(initial));
        }
        Ok(match missing(&checker.typed.types, normalized) {
            None if early_unsized_tail(checker, source, assumptions, normalized)? => {
                rejected(Some(regions::Capability::Sized))
            }
            None => Conditions::Complete,
            Some(capability) => rejected(Some(capability)),
        })
    }

    pub(in crate::names::types) fn has_implementation_conditions(&self) -> bool {
        self.body_condition_mode == Some(true)
            && self
                .implementation_conditions
                .as_ref()
                .is_some_and(|work| !work.checks.is_empty() && !work.untracked_binder)
    }

    pub(in crate::names::types) fn publish_implementation_conditions(
        &mut self,
        typed: &mut TypedCrate,
        (body, source): (Site, Site),
        (start, end): (Position, Position),
    ) -> FactResult<()> {
        let work = self
            .implementation_conditions
            .as_mut()
            .ok_or(Missing("implementation condition state"))?;
        work.finish_groups();
        for &clause in &work.specialized {
            typed.intern_quantified(clause);
        }
        let proof = typed.contracts.dispatch_proofs.len();
        typed.contracts.dispatch_proofs.push(DispatchProof {
            body,
            source,
            owned: start.region..end.region,
            facts: start.facts..end.facts,
            requirements: start.requirements..end.requirements,
        });
        let scoped = typed
            .contracts
            .scoped_proofs
            .get_or_insert_with(Box::default);
        let groups = scoped.add_groups(&work.groups)?;
        let allocations = output_index(scoped.allocations.len())?;
        let effects = output_index(scoped.condition_effects.len())?;
        scoped.allocations.extend_from_slice(&work.allocations);
        for mut effect in work.effects.drain(..) {
            for position in [&mut effect.start, &mut effect.end] {
                position.facts += start.facts;
                position.requirements += start.requirements;
            }
            scoped.condition_effects.push(effect);
        }
        scoped.push_implementation(
            proof,
            ConditionLayout {
                groups,
                allocations: allocations..output_index(scoped.allocations.len())?,
                effects: effects..output_index(scoped.condition_effects.len())?,
            },
        )?;
        Ok(())
    }

    pub(super) fn nested_condition_binder(&mut self) -> FactResult<()> {
        if self.retains_implementation_condition() {
            self.implementation_conditions
                .as_mut()
                .ok_or(Missing("implementation condition state"))?
                .untracked_binder = true;
        }
        Ok(())
    }
}

pub(super) fn proves_builtin_sizing(
    checker: &mut Checker<'_>,
    source: Site,
    assumptions: &Assumptions,
    key: Application,
) -> Result<bool> {
    if key.arguments != List::EMPTY || key.lifetimes != List::EMPTY {
        return Ok(false);
    }
    let Some(language) = checker.constant_language.as_deref() else {
        return Ok(false);
    };
    let definition = Some(key.definition);
    let sized_trait = definition == language.sized;
    let types = &checker.typed.types;
    let formed = |require_sized| {
        (if require_sized {
            types.sized(key.subject)
        } else {
            types.well_formed(key.subject)
        }) || types.has_parameters(key.subject)
            && assumptions.implied.iter().any(|&(_, premise)| {
                matches!(premise, Predicate::Capability(_, capability, _)
                    if capability.implies(regions::Capability::Sized))
            })
            && checker
                .typed
                .storage_formation([(key.subject, require_sized)], |ty| {
                    assumptions.implied.iter().any(|&(_, premise)| {
                        matches!(premise, Predicate::Capability(subject, capability, _)
                            if subject == ty && capability.implies(regions::Capability::Sized))
                    })
                })
    };
    let builtin = if sized_trait {
        formed(true)
    } else {
        // The ordinary Destruct trait holds for every well-formed
        // type. Const contexts check the qualification separately.
        (definition == language.pointee_sized
            || definition == language.destruct
            || definition == language.meta_sized && !types.foreign_tail(key.subject))
            && formed(false)
    };
    Ok(builtin && !(sized_trait && early_unsized_tail(checker, source, assumptions, key.subject)?))
}

// Before aggregate properties are computed, every interned nominal starts
// optimistically marked `SIZED`. Walk struct tails on demand so early
// capability and `Sized` checks reject blanket `T: Sized` impls on unsized
// aggregates such as `CStr`, `OsStr`, or `Wrapper<[u8]>`.
pub(super) fn early_unsized_tail(
    checker: &mut Checker<'_>,
    source: Site,
    assumptions: &Assumptions,
    mut ty: TypeId,
) -> Result<bool> {
    if checker.status.aggregate_properties_ready
        || !matches!(
            checker.typed.types.get(ty),
            Shape::Aggregate(..) | Shape::Tuple(_) | Shape::Pattern(..)
        )
    {
        return Ok(false);
    }
    for _ in 0..128 {
        if assumptions.implied.iter().any(|&(_, predicate)| {
            matches!(
                predicate,
                Predicate::Capability(subject, cap, _)
                    if subject == ty && cap.implies(regions::Capability::Sized)
            )
        }) {
            return Ok(false);
        }
        let types = &checker.typed.types;
        match types.get(ty) {
            Shape::Tuple(fields) => {
                let Some(&last) = types.lists.get(fields).last() else {
                    return Ok(false);
                };
                ty = last;
            }
            Shape::Pattern(base, _) => ty = base,
            Shape::Aggregate(def, nominal, regions, args) => {
                if !types.sized(ty) {
                    return Ok(true);
                }
                let aggregates = &checker.typed.aggregates;
                let Some(tail_index) = aggregates.struct_tail(nominal) else {
                    return Ok(false);
                };
                if let Some(tail) = aggregates.applied_field(ty, tail_index).resolved() {
                    ty = tail;
                    continue;
                }
                let field_before = aggregates.fields[tail_index as usize].ty;
                let shapes_before = types.shapes.len();
                let Some(field) = checker.demand_struct_tail(nominal, source)? else {
                    return Ok(false);
                };
                if checker.typed.types.shapes.len() != shapes_before || field_before != field {
                    checker.typed.types.publication_revision += 1;
                }
                let types = &checker.typed.types;
                if !types.has_parameters(field) {
                    ty = field;
                } else if let Shape::Parameter(parameter, _) = types.get(field) {
                    let applied = types.arguments.get(args);
                    let Some(Argument::Type(applied)) =
                        checker.generics.argument(def, applied, parameter)
                    else {
                        return Ok(false);
                    };
                    let Some(concrete) = applied.concrete() else {
                        return Ok(false);
                    };
                    ty = concrete;
                } else if types.contains_projection(field) {
                    return Ok(false);
                } else {
                    let region_args = types.region_lists.get(regions).to_vec();
                    let applied = types.arguments.get(args).to_vec();
                    let mut terms = Terms::default();
                    let substituted = super::substitute_type(
                        checker,
                        source,
                        &mut terms,
                        field,
                        Some(def),
                        &region_args,
                        &applied,
                    )?;
                    let Some(concrete) = substituted.concrete() else {
                        return Ok(false);
                    };
                    ty = concrete;
                }
            }
            Shape::Projection(..) => return Ok(false),
            _ => return Ok(!types.sized(ty)),
        }
    }
    Ok(false)
}
