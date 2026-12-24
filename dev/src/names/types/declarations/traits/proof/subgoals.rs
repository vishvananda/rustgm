use super::{
    Application, Argument, Assumptions, Checker, DefId, Evidence, Goal, HashMap, HashSet,
    Implementation, List, Missing, NonZeroU32, Outcome, Predicate, Region, Result, Shape, Site,
    Terms, TraitProof, TypeId, Types, WitnessMode, formation, regions,
};
use crate::names::types::FactResult;
use crate::names::types::store::{ObjectBound, TypeCheckpoint};

type PremiseKey = (Application, bool, Option<WitnessMode>);

#[derive(Default)]
pub(super) struct ClosedSubgoals {
    scope: Option<Scope>,
    revision: usize,
    proven: HashSet<PremiseKey>,
    // Conditional on the enclosing auto-trait proof succeeding. Discard
    // on backtracking, even if the stable type checkpoint has not moved.
    provisional: HashSet<PremiseKey>,
    // Undo only entries first established inside a rejected probe. A
    // sibling can still rely on the enclosing chain's earlier work.
    inserted: Vec<(PremiseKey, u16)>,
    type_walk: ClosedTypeWalk,
    static_types: HashSet<TypeId>,
    region_requirements: HashSet<Predicate>,
    region_proof: Option<Box<regions::Proof>>,
    selections: Option<Box<RegionSelections>>,
}

struct Scope {
    inductive_depth: u16,
    stable: TypeCheckpoint,
    assumptions: usize,
    discharge_static_regions: bool,
    selection_site: Option<Site>,
}

type RegionEquality = (Region, Region);
type SelectionKey = (Application, Option<NonZeroU32>, WitnessMode);

#[derive(Default)]
struct RegionSelections {
    // A probe may discard its argument list while all the types in
    // that list survive. Re-intern these arguments on a cache hit.
    instantiations: HashMap<SelectionKey, (Implementation, std::ops::Range<usize>)>,
    arguments: Vec<Argument>,
    entries: HashMap<SelectionKey, RegionSelection>,
    witnessed: HashMap<Application, (WitnessRange, RegionSelection)>,
    requirements: Vec<Predicate>,
    equalities: Vec<RegionEquality>,
    repeated: HashSet<RegionEquality>,
    repeated_requirements: HashSet<Predicate>,
}

// Evidence for an associated member may be stable even though selecting
// its parent allocated fresh witnesses. Only the branch that still owns
// those witnesses and the exact obligations can reuse that selection.
struct WitnessRange {
    end: NonZeroU32,
    requirements: usize,
    equalities: usize,
}

struct RegionSelection {
    evidence: Evidence,
    requirements: std::ops::Range<usize>,
    equalities: std::ops::Range<usize>,
}

#[derive(Default)]
pub(super) struct InstanceSelections {
    revision: usize,
    entries: HashMap<Application, Evidence>,
    projections: HashMap<(DefId, Application), TypeId>,
}

impl InstanceSelections {
    fn refresh(&mut self, revision: usize) {
        if self.revision != revision {
            self.entries.clear();
            self.projections.clear();
            self.revision = revision;
        }
    }
}

const SELECTION_LIMIT: usize = 4096;
const EFFECTS_PER_SELECTION: usize = 256;
const EFFECTS_LIMIT: usize = 16_384;

impl RegionSelections {
    fn clear(&mut self) {
        self.entries.clear();
        self.witnessed.clear();
        self.instantiations.clear();
        self.arguments.clear();
        self.requirements.clear();
        self.equalities.clear();
        self.repeated.clear();
        self.repeated_requirements.clear();
    }

    fn has_capacity(&self, count: usize) -> bool {
        self.entries.len() + self.witnessed.len() + self.instantiations.len() < SELECTION_LIMIT
            && count <= EFFECTS_PER_SELECTION
            && self.requirements.len() + self.equalities.len() + self.arguments.len() + count
                <= EFFECTS_LIMIT
    }

    fn retain(
        &mut self,
        key: SelectionKey,
        witnesses: Option<WitnessRange>,
        evidence: Evidence,
        requirements: &[Predicate],
        equalities: &[RegionEquality],
    ) {
        let first_required = self.requirements.len();
        let first_equal = self.equalities.len();
        let count = requirements.len() + equalities.len();
        if !self.has_capacity(count) {
            return;
        }
        self.requirements.extend_from_slice(requirements);
        self.equalities.extend_from_slice(equalities);
        let proof = RegionSelection {
            evidence,
            requirements: first_required..self.requirements.len(),
            equalities: first_equal..self.equalities.len(),
        };
        if let Some(range) = witnesses {
            self.witnessed.insert(key.0, (range, proof));
        } else {
            self.entries.insert(key, proof);
        }
    }

    fn compact<T: Copy + Eq + std::hash::Hash>(
        repeated: &mut HashSet<T>,
        facts: &mut Vec<T>,
        start: usize,
    ) {
        // Repeated sibling proofs can contribute the same facts. There are
        // no newly allocated witnesses or ordered proof records here. Keep the
        // first occurrence of each fact in this proof's suffix.
        let end = facts.len();
        let mut written = start;
        if end - start <= 12 {
            for read in start..end {
                let fact = facts[read];
                if !facts[start..written].contains(&fact) {
                    facts[written] = fact;
                    written += 1;
                }
            }
        } else {
            repeated.clear();
            for read in start..end {
                let fact = facts[read];
                if repeated.insert(fact) {
                    facts[written] = fact;
                    written += 1;
                    if written - start == EFFECTS_PER_SELECTION {
                        // This block has reached the per-proof replay bound.
                        // Keep the rest verbatim without growing the set.
                        facts.copy_within(read + 1..end, written);
                        written += end - read - 1;
                        break;
                    }
                }
            }
        }
        facts.truncate(written);
    }
}

impl ClosedSubgoals {
    fn reset_proofs(&mut self, revision: usize) {
        self.revision = revision;
        self.proven.clear();
        self.provisional.clear();
        self.inserted.clear();
        self.region_requirements.clear();
        if let Some(selections) = &mut self.selections {
            selections.clear();
        }
        if let Some(proof) = &mut self.region_proof {
            proof.forget_type_summaries();
        }
    }

    fn static_type(&mut self, types: &Types, ty: TypeId) -> bool {
        !types.has_parameters(ty)
            && (!types.has_regions(ty)
                || self.static_types.contains(&ty)
                || self
                    .type_walk
                    .check(types, ty, false, Some(&mut self.static_types)))
    }

    fn complete_static_requirements(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        requirements: &[Predicate],
    ) -> bool {
        for &requirement in requirements {
            let ty = match requirement {
                Predicate::WellFormed(ty) | Predicate::Type(ty, Region::Static) => ty,
                Predicate::Region(Region::Static, Region::Static) => continue,
                _ => return false,
            };
            if self.region_requirements.contains(&requirement) {
                continue;
            }
            let types = &checker.typed.types;
            if self
                .scope
                .as_ref()
                .is_none_or(|scope| !scope.stable.retains_type(ty))
                || types.contains_projection(ty)
                || !self.static_type(types, ty)
            {
                return false;
            }
            // Check static debts with no witness or caller facts before
            // removing them from the main proof.
            let proof = self.region_proof.get_or_insert_with(Box::default);
            proof.start(0, 0, &[]);
            proof.predicate(&checker.typed, requirement, false, source);
            if proof
                .check_outlives(checker.graph, source, formation::ARGUMENT_LIFETIME)
                .is_err()
            {
                return false;
            }
            self.region_requirements.insert(requirement);
        }
        true
    }
}

impl TraitProof {
    pub(super) fn instance_selection_key(
        &self,
        assumptions: &Assumptions,
        goal: &Goal,
        key: Application,
    ) -> bool {
        goal.origin.is_none() && !goal.assumption_only && self.stable_instance_key(assumptions, key)
    }

    fn stable_instance_key(&self, assumptions: &Assumptions, key: Application) -> bool {
        let Some((environment, stable)) = &self.instance_scope else {
            return false;
        };
        // The same proof engine also runs with caller assumptions and
        // candidate-local witnesses. Neither can escape into this cache.
        *environment == std::ptr::from_ref(assumptions).addr()
            && self.next_witness.is_none()
            && self.witness_mode == WitnessMode::Matched
            && self.constant_request.is_none()
            && self
                .quantified_witnesses
                .as_ref()
                .is_none_or(|witnesses| witnesses.depth == 0)
            && self
                .implementation_conditions
                .as_ref()
                .is_none_or(|work| !work.in_scope())
            && !self.active.contains_key(&key)
            && stable.retains_application(key.subject, key.lifetimes, key.arguments)
    }

    // During executable discovery, distinct callers often ask for the
    // same concrete associated type. The projection itself may be local to
    // a candidate probe. Key its member and stable input lists instead.
    pub(super) fn select_constraint_result(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        projection: TypeId,
        scope: (u32, super::constraints::Normalization<'_>),
    ) -> Result<Option<TypeId>> {
        use super::constraints::Normalization;
        let select = |proof: &mut Self, checker: &mut Checker<'_>| {
            proof.select_constraint_result_uncached(checker, source, assumptions, projection, scope)
        };
        if self.instance_scope.is_none()
            || scope.0 != 0
            || !matches!(
                scope.1,
                Normalization::Constraint | Normalization::PendingCondition(..)
            )
        {
            return select(self, checker);
        }
        let key = checker.projection_goal(projection);
        if !self.stable_instance_key(assumptions, key.1) || checker.family(key.0).is_some() {
            return select(self, checker);
        }
        let revision = checker.type_publication_revision();
        if let Some(memo) = &mut self.instance_selections {
            memo.refresh(revision);
            if let Some(&result) = memo.projections.get(&key) {
                return Ok(Some(result));
            }
        }
        let effects = (self.requirements.len(), self.equalities.len());
        let state = self.scoped_selection_state();
        let result = select(self, checker)?;
        if let Some(ty) = result
            && revision == checker.type_publication_revision()
            && state == self.scoped_selection_state()
            && effects == (self.requirements.len(), self.equalities.len())
            && self
                .instance_scope
                .as_ref()
                .is_some_and(|(_, stable)| stable.retains_type(ty))
            && closed_type(&checker.typed.types, ty, true)
            && key.1.has_runtime_inputs(&checker.typed)
        {
            let memo = self.instance_selections.get_or_insert_with(Box::default);
            memo.refresh(revision);
            if memo.projections.len() < SELECTION_LIMIT {
                memo.projections.insert(key, ty);
            }
        }
        Ok(result)
    }

    pub(super) fn select_instance_cached(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        key: Application,
    ) -> Result<Outcome> {
        let revision = checker.type_publication_revision();
        if let Some(memo) = &mut self.instance_selections {
            memo.refresh(revision);
            if let Some(&evidence) = memo.entries.get(&key) {
                return Ok(Outcome::Proven(evidence));
            }
        }
        let effects = (self.requirements.len(), self.equalities.len());
        let state = self.scoped_selection_state();
        let outcome = if self.scoped_selection_key(checker, source, assumptions, key) {
            self.select_scoped(checker, source, terms, assumptions, goal, key)?
        } else {
            self.select_key_uncached(checker, source, terms, assumptions, goal, Some(key))?
        };
        // Across calls retain only the selection, never a caller's debt.
        if let Outcome::Proven(
            evidence @ Evidence::Implemented {
                arguments,
                lifetimes,
                ..
            },
        ) = outcome
            && revision == checker.type_publication_revision()
            && state == self.scoped_selection_state()
            && effects == (self.requirements.len(), self.equalities.len())
            && self
                .instance_scope
                .as_ref()
                .ok_or(Missing("instance scope"))?
                .1
                .retains_application(key.subject, lifetimes, arguments)
            && !key.contains_projection(&checker.typed.types)
            && key.has_runtime_inputs(&checker.typed)
        {
            let memo = self.instance_selections.get_or_insert_with(Box::default);
            memo.refresh(revision);
            if memo.entries.len() < SELECTION_LIMIT {
                memo.entries.insert(key, evidence);
            }
        }
        Ok(outcome)
    }

    // An ordinary trait between two auto-trait proofs breaks the cycle
    // chain. Give the inner proof a separate cache for its own siblings.
    pub(super) fn suspend_outer_subgoals(&mut self) -> Option<Box<ClosedSubgoals>> {
        if self
            .closed_subgoals
            .as_ref()
            .and_then(|memo| memo.scope.as_ref())
            .is_some_and(|scope| scope.inductive_depth != self.inductive_depth)
        {
            self.closed_subgoals.take()
        } else {
            None
        }
    }

    pub(super) fn begin_candidate_subgoals(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        owner: DefId,
    ) -> bool {
        // A single premise has no sibling to reuse its proof. Start a
        // transaction-local cache at the first fork in the obligation graph.
        if self
            .closed_subgoals
            .as_ref()
            .is_some_and(|memo| memo.scope.is_some())
            || checker
                .owner_predicates(owner)
                .iter()
                .filter(|&&(_, predicate)| matches!(predicate, Predicate::Trait(_)))
                .nth(1)
                .is_none()
        {
            return false;
        }
        self.begin_subgoals(checker, source, assumptions, false)
    }

    pub(super) fn begin_subgoals(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        discharge_static_regions: bool,
    ) -> bool {
        let memo = self.closed_subgoals.get_or_insert_with(Box::default);
        if memo.scope.is_some() {
            return false;
        }
        memo.scope = Some(Scope {
            inductive_depth: self.inductive_depth,
            stable: checker.typed.types.checkpoint(),
            assumptions: std::ptr::from_ref(assumptions).addr(),
            discharge_static_regions,
            selection_site: (checker.for_lowir && !checker.listing.semantics).then_some(source),
        });
        memo.revision = checker.type_publication_revision();
        true
    }

    pub(super) fn end_subgoals(&mut self, checker: &Checker<'_>) -> FactResult<()> {
        let memo = self
            .closed_subgoals
            .as_mut()
            .ok_or(Missing("closed subgoal stack"))?;
        memo.scope = None;
        memo.reset_proofs(checker.type_publication_revision());
        memo.static_types.clear();
        Ok(())
    }

    pub(super) fn retain_inherent_premise(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
    ) -> Result<Option<bool>> {
        self.witness_mode = WitnessMode::Fresh;
        let mut outcome = self.select(checker, source, terms, assumptions, goal)?;
        if self.witness_mode == WitnessMode::Opened
            && matches!(outcome, Outcome::Missing | Outcome::Deferred)
        {
            self.witness_mode = WitnessMode::Matched;
            outcome = self.select(checker, source, terms, assumptions, goal)?;
        }
        Ok(match outcome {
            Outcome::Proven(Evidence::Implemented {
                implementation,
                lifetimes,
                arguments,
            }) => {
                checker.typed.traits.dispatch_uses.push((
                    source,
                    implementation.owner,
                    lifetimes,
                    arguments,
                ));
                Some(true)
            }
            Outcome::Proven(_) => Some(true),
            Outcome::Partial | Outcome::Deferred => Some(false),
            Outcome::Missing => None,
        })
    }

    pub(in crate::names::types::declarations::traits) fn check_closed_projection(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: Application,
        regions: &mut regions::Proof,
    ) -> Result<Option<Evidence>> {
        // This cache belongs to a single proof in a fixed environment.
        let owns_scope = self.begin_subgoals(checker, source, assumptions, true);
        // Retain the instantiated header in the declaration's proof scope.
        // The caller-facing projection result uses the original captures.
        let open = checker.inspect_traits && goal.has_regions(&checker.typed.types);
        let result = self.check_declaration_application(
            (checker, source, terms),
            assumptions,
            goal,
            regions,
            open,
        );
        if owns_scope {
            self.end_subgoals(checker)?;
        }
        result
    }

    pub(super) fn scoped_selection_key(
        &self,
        checker: &Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        key: Application,
    ) -> bool {
        let Some(scope) = self
            .closed_subgoals
            .as_ref()
            .and_then(|memo| memo.scope.as_ref())
        else {
            return false;
        };
        let types = &checker.typed.types;
        scope.selection_site == Some(source)
            && scope.assumptions == std::ptr::from_ref(assumptions).addr()
            && (self.next_witness.is_none() || self.depth != 0)
            && self
                .quantified_witnesses
                .as_ref()
                .is_none_or(|witnesses| witnesses.depth == 0)
            && self
                .implementation_conditions
                .as_ref()
                .is_none_or(|work| !work.in_scope())
            && scope
                .stable
                .retains_application(key.subject, key.lifetimes, key.arguments)
            && if key.has_regions(types) {
                !scope.discharge_static_regions
            } else {
                self.depth != 0
                    && matches!(types.get(key.subject),
                        Shape::Aggregate(_, _, _, arguments) if arguments != List::EMPTY)
            }
            && !key.contains_projection(types)
            && !self.active.contains_key(&key)
            && checker.closed_trait_inputs_with(key, |ty| {
                !key.has_regions(types)
                    && self.depth != 0
                    && matches!(
                        types.get(key.subject),
                        Shape::Aggregate(_, _, _, arguments) if arguments != List::EMPTY
                    )
                    || !types.has_parameters(ty)
            })
    }

    pub(super) fn witnessed_member(
        &self,
        checker: &Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        key: Application,
    ) -> Option<Evidence> {
        let next = self.next_witness?;
        let memo = self.closed_subgoals.as_ref()?;
        let selections = memo.selections.as_ref()?;
        let (range, proof) = selections.witnessed.get(&key)?;
        // A probe can rewind its effects and later allocate the same
        // numbered witnesses. Check the original facts at their recorded positions.
        let required = range.requirements..range.requirements + proof.requirements.len();
        let equal = range.equalities..range.equalities + proof.equalities.len();
        (range.end <= next
            && self.witness_mode == WitnessMode::Matched
            && self.constant_request.is_none()
            && memo.revision == checker.type_publication_revision()
            && self.scoped_selection_key(checker, source, assumptions, key)
            && self.requirements.get(required)?
                == &selections.requirements[proof.requirements.clone()]
            && self.equalities.get(equal)? == &selections.equalities[proof.equalities.clone()])
            .then_some(proof.evidence)
    }

    pub(super) fn select_scoped(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        key: Application,
    ) -> Result<Outcome> {
        let revision = checker.type_publication_revision();
        let memo = self
            .closed_subgoals
            .as_mut()
            .ok_or(Missing("closed subgoals"))?;
        if memo.revision != revision {
            memo.reset_proofs(revision);
        }
        // The same inputs may be checked both with and without a supply of
        // witnesses. Reuse only within this exact supply and opening mode.
        let selection = (key, self.next_witness, self.witness_mode);
        if let Some(selections) = &memo.selections {
            if let Some(proof) = selections.entries.get(&selection) {
                self.requirements
                    .extend_from_slice(&selections.requirements[proof.requirements.clone()]);
                self.equalities
                    .extend_from_slice(&selections.equalities[proof.equalities.clone()]);
                return Ok(Outcome::Proven(proof.evidence));
            }
            if let Some((implementation, range)) = selections.instantiations.get(&selection) {
                let arguments = checker
                    .typed
                    .types
                    .arguments
                    .intern(&selections.arguments[range.clone()]);
                return Ok(Outcome::Proven(Evidence::Implemented {
                    implementation: *implementation,
                    arguments,
                    lifetimes: List::EMPTY,
                }));
            }
        }
        let effects = (self.requirements.len(), self.equalities.len());
        let mut state = self.scoped_selection_state();
        let result =
            self.select_key_uncached(checker, source, terms, assumptions, goal, Some(key))?;
        let witnesses = match (state.0, self.next_witness) {
            (Some(start), Some(end)) if end > start && state.1 == WitnessMode::Matched => {
                state.0 = Some(end);
                Some(WitnessRange {
                    end,
                    requirements: effects.0,
                    equalities: effects.1,
                })
            }
            _ => None,
        };
        if let Outcome::Proven(
            evidence @ Evidence::Implemented {
                arguments,
                lifetimes,
                implementation,
            },
        ) = result
            && revision == checker.type_publication_revision()
            && state == self.scoped_selection_state()
        {
            let memo = self
                .closed_subgoals
                .as_mut()
                .ok_or(Missing("closed subgoals"))?;
            let scope = memo.scope.as_ref().ok_or(Missing("active scope"))?;
            // Closed projections can discharge static obligations locally.
            // Keep that decision with their caller.
            if scope.discharge_static_regions
                && (witnesses.is_some()
                    || effects != (self.requirements.len(), self.equalities.len()))
            {
                return Ok(result);
            }
            let stable = &scope.stable;
            let requirements = &self.requirements[effects.0..];
            // The caller still checks the original obligations. Replays
            // must not refer to types a candidate may roll back.
            if stable.retains_application(key.subject, lifetimes, arguments)
                && requirements.iter().all(|&required| match required {
                    Predicate::Region(..) => true,
                    Predicate::Type(ty, _) | Predicate::WellFormed(ty) => stable.retains_type(ty),
                    _ => false,
                })
            {
                let selections = memo.selections.get_or_insert_with(Box::default);
                if witnesses.is_none() {
                    RegionSelections::compact(
                        &mut selections.repeated,
                        &mut self.equalities,
                        effects.1,
                    );
                    RegionSelections::compact(
                        &mut selections.repeated_requirements,
                        &mut self.requirements,
                        effects.0,
                    );
                }
                selections.retain(
                    selection,
                    witnesses,
                    evidence,
                    &self.requirements[effects.0..],
                    &self.equalities[effects.1..],
                );
            } else if witnesses.is_none()
                && lifetimes == List::EMPTY
                && requirements.is_empty()
                && self.equalities.len() == effects.1
            {
                // A generic iterator can prove the same input trait for
                // both the adapter and its projected item. Keep only type
                // arguments that predate this proof, with no new obligations.
                let items = checker.typed.types.arguments.get(arguments);
                let selections = memo.selections.get_or_insert_with(Box::default);
                if selections.has_capacity(items.len())
                    && items.iter().all(|&item| match item {
                        Argument::Type(ty) => {
                            ty.concrete().is_some_and(|id| stable.retains_type(id))
                        }
                        Argument::Const(_) => false,
                    })
                {
                    let start = selections.arguments.len();
                    selections.arguments.extend_from_slice(items);
                    let range = start..selections.arguments.len();
                    selections
                        .instantiations
                        .insert(selection, (implementation, range));
                }
            }
        }
        Ok(result)
    }

    pub(super) fn scoped_selection_state(
        &self,
    ) -> (
        Option<NonZeroU32>,
        WitnessMode,
        usize,
        u32,
        u32,
        bool,
        bool,
        bool,
    ) {
        (
            self.next_witness,
            self.witness_mode,
            self.quantified_witnesses
                .as_ref()
                .map_or(0, |witnesses| witnesses.origins.len()),
            self.cycle_hits,
            self.alias_equalities,
            self.evidence.rejected_negative,
            self.evidence.opaque_assumption,
            self.callable_lifetime_mismatch,
        )
    }

    pub(super) fn provisional_mark(&self) -> usize {
        self.closed_subgoals
            .as_ref()
            .map_or(0, |memo| memo.inserted.len())
    }

    pub(super) fn discard_provisional_auto_traits(&mut self, mark: usize) {
        if let Some(memo) = &mut self.closed_subgoals {
            let first = mark.min(memo.inserted.len());
            for (key, _) in memo.inserted.drain(first..) {
                memo.provisional.remove(&key);
            }
        }
    }

    // A waiting field and its siblings form one level of obligations.
    // Only direct premises introduced at that level can unblock it.
    pub(super) fn retain_sibling_premises(&mut self, mark: usize) -> bool {
        let Some(memo) = &mut self.closed_subgoals else {
            return false;
        };
        let mut keep = mark;
        for index in mark..memo.inserted.len() {
            let (key, depth) = memo.inserted[index];
            if depth > self.depth + 1 || self.active.contains_key(&key.0) {
                memo.provisional.remove(&key);
            } else {
                memo.inserted[keep] = (key, depth);
                keep += 1;
            }
        }
        memo.inserted.truncate(keep);
        keep > mark
    }

    pub(super) fn check_premise(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
    ) -> Result<Option<bool>> {
        Ok(
            match self.select_premise(checker, source, terms, assumptions, goal)? {
                Outcome::Missing => None,
                Outcome::Partial | Outcome::Deferred => Some(false),
                Outcome::Proven(_) => Some(true),
            },
        )
    }

    pub(super) fn select_premise(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
    ) -> Result<Outcome> {
        let Some(memo) = self.closed_subgoals.as_mut() else {
            return self.select(checker, source, terms, assumptions, goal);
        };
        let Some(scope) = memo
            .scope
            .as_ref()
            .filter(|scope| scope.assumptions == std::ptr::from_ref(assumptions).addr())
        else {
            return self.select(checker, source, terms, assumptions, goal);
        };
        let discharge_static_regions = scope.discharge_static_regions;
        // Only a pure auto-trait chain may establish a provisional
        // result. Another sibling may use that result as a premise of
        // an ordinary trait while the same marker proof is active.
        let chain_depth = scope.inductive_depth;
        let key = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?;
        let cache_key = key
            .filter(|key| {
                // A candidate probe can rewind types allocated during this
                // query. Only keys that survived every possible rewind qualify.
                scope
                    .stable
                    .retains_application(key.subject, key.lifetimes, key.arguments)
                    && (!self.active.contains_key(key)
                        || checker.is_auto_trait(goal.definition)
                            && self
                                .active
                                .get(key)
                                .is_some_and(|&(depth, _)| depth + 1 < self.depth))
                    && !key.contains_projection(&checker.typed.types)
            })
            .filter(|&key| {
                checker.closed_trait_inputs_with(key, |ty| {
                    let types = &checker.typed.types;
                    if discharge_static_regions {
                        memo.static_type(types, ty)
                    } else {
                        !types.has_regions(ty)
                            && (!types.has_parameters(ty) || checker.is_auto_trait(goal.definition))
                    }
                })
            })
            // Probes suppress witnesses. Share a proof only with requests
            // that use the same allocation policy.
            .map(|key| {
                (
                    key,
                    goal.assumption_only,
                    self.next_witness.map(|_| self.witness_mode),
                )
            });
        // A body proof can allocate region witnesses. Its cycle-dependent
        // answers are reusable in the same mode only when selection left
        // the witness counter and all region effects unchanged.
        let can_reuse =
            self.opaque_depth == 0 && !goal.assumption_only && self.constant_request.is_none();
        let revision = checker.type_publication_revision();
        if let Some(key) = cache_key {
            let memo = self
                .closed_subgoals
                .as_mut()
                .ok_or(Missing("closed subgoals"))?;
            // Header and storage demands may publish facts during selection.
            if memo.revision != revision {
                memo.reset_proofs(revision);
            }
            if memo.proven.contains(&key) {
                return Ok(Outcome::Proven(Evidence::Builtin));
            }
            if can_reuse && memo.provisional.contains(&key) {
                self.active_premise_uses += u32::from(self.active.contains_key(&key.0));
                // Parent goals also inherit this dependency on a cycle.
                self.cycle_hits += 1;
                self.cycle_depth = self.cycle_depth.min(chain_depth + 1);
                return Ok(Outcome::Proven(Evidence::Builtin));
            }
        }
        let requirements = self.requirements.len();
        let cycles = self.cycle_hits;
        let active_uses = self.active_premise_uses;
        let effects = (self.equalities.len(), self.next_witness, self.witness_mode);
        let outcome = self.select_key(checker, source, terms, assumptions, goal, key)?;
        if let Some(key) = cache_key
            && matches!(outcome, Outcome::Proven(_))
            && revision == checker.type_publication_revision()
            && (cycles == self.cycle_hits
                || can_reuse
                    && self.inductive_depth == chain_depth
                    && self.active_premise_uses == active_uses
                    && checker.is_auto_trait(goal.definition))
            && effects == (self.equalities.len(), self.next_witness, self.witness_mode)
        {
            let memo = self
                .closed_subgoals
                .as_mut()
                .ok_or(Missing("closed subgoals"))?;
            if self.requirements.len() == requirements
                || discharge_static_regions
                    && memo.complete_static_requirements(
                        checker,
                        source,
                        &self.requirements[requirements..],
                    )
            {
                self.requirements.truncate(requirements);
                if cycles != self.cycle_hits {
                    if memo.provisional.len() < SELECTION_LIMIT && memo.provisional.insert(key) {
                        memo.inserted.push((key, self.depth));
                    }
                } else if memo.proven.len() < SELECTION_LIMIT {
                    memo.proven.insert(key);
                }
            }
        }
        Ok(outcome)
    }
}

pub(in crate::names::types::declarations) fn closed_type(
    types: &Types,
    root: TypeId,
    allow_local: bool,
) -> bool {
    !types.has_parameters(root)
        && (!types.has_regions(root)
            || ClosedTypeWalk::default().check(types, root, allow_local, None))
}

#[derive(Default)]
struct ClosedTypeWalk {
    work: Vec<(TypeId, u32)>,
    seen: HashSet<(TypeId, u32)>,
}

impl ClosedTypeWalk {
    fn check(
        &mut self,
        types: &Types,
        root: TypeId,
        allow_local: bool,
        cache: Option<&mut HashSet<TypeId>>,
    ) -> bool {
        if !self.check_inner(types, root, allow_local, cache.as_deref()) {
            return false;
        }
        if let Some(cache) = cache {
            // Strict checks admit only static regions. Every visited child
            // is also closed when tested as a root.
            cache.extend(self.seen.iter().map(|&(ty, _)| ty));
        }
        true
    }

    fn check_inner(
        &mut self,
        types: &Types,
        root: TypeId,
        allow_local: bool,
        cache: Option<&HashSet<TypeId>>,
    ) -> bool {
        let Self { work, seen } = self;
        work.clear();
        seen.clear();
        work.push((root, 0));
        while let Some((ty, depth)) = work.pop() {
            if !types.has_regions(ty)
                || cache.is_some_and(|cache| cache.contains(&ty))
                || !seen.insert((ty, depth))
            {
                continue;
            }
            if !Self::visit(types, ty, depth, allow_local, work) {
                return false;
            }
        }
        true
    }

    fn visit(
        types: &Types,
        ty: TypeId,
        depth: u32,
        allow_local: bool,
        work: &mut Vec<(TypeId, u32)>,
    ) -> bool {
        let local = |region, depth| {
            region == Region::Static
                || allow_local
                    && matches!(region, Region::Bound { depth: binder, .. } if binder < depth)
        };
        match types.get(ty) {
            Shape::Reference(_, region, child) if local(region, depth) => work.push((child, depth)),
            Shape::Pointer(_, child)
            | Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Slice(child) => work.push((child, depth)),
            Shape::Tuple(items) => {
                work.extend(types.lists.get(items).iter().map(|&ty| (ty, depth)));
            }
            Shape::Function {
                binders,
                parameters,
                result,
                ..
            } if binders == 0 || allow_local => {
                work.extend(
                    types
                        .lists
                        .get(parameters)
                        .iter()
                        .map(|&ty| (ty, depth + 1)),
                );
                work.push((result, depth + 1));
            }
            Shape::Reference(..) | Shape::Function { .. } => return false,
            // An object with an inferred lifetime must still consider
            // headers fixing it to 'static, including inside a nominal.
            Shape::Object(region, bounds) => {
                if !local(region, depth) {
                    return false;
                }
                for &bound in types.object_bound_list(bounds) {
                    if matches!(bound, ObjectBound::SelfOutlives(r) if !local(r, depth)) {
                        return false;
                    }
                    let Some(inputs) = bound.inputs() else {
                        continue;
                    };
                    if inputs.binders != 0 && !allow_local {
                        return false;
                    }
                    let nesting = depth + u32::from(inputs.binders != 0);
                    if types
                        .region_lists
                        .get(inputs.lifetimes)
                        .iter()
                        .any(|&region| !local(region, nesting))
                    {
                        return false;
                    }
                    for &argument in types.arguments.get(inputs.arguments) {
                        if let Argument::Type(ty) = argument {
                            work.push((ty.canonical_type(), nesting));
                        }
                    }
                    if let Some(result) = bound.result() {
                        work.push((result, nesting));
                    }
                }
            }
            // A nominal adapter may have no lifetime arguments of its own.
            // Its closure can still return a borrow or capture one from the
            // current body. Such a proof belongs to the caller's region scope.
            Shape::Closure(_, signature, arguments, environment) => {
                work.extend([(signature, depth), (environment, depth)]);
                for &argument in types.arguments.get(arguments) {
                    if let Argument::Type(ty) = argument
                        && let Some(ty) = ty.concrete()
                    {
                        work.push((ty, depth));
                    }
                }
            }
            Shape::Aggregate(_, _, regions, arguments)
            | Shape::Item(_, _, arguments, regions)
            | Shape::Opaque(_, _, regions, arguments) => {
                if types
                    .region_lists
                    .get(regions)
                    .iter()
                    .any(|&region| !local(region, depth))
                {
                    return false;
                }
                work.extend(
                    types
                        .arguments
                        .get(arguments)
                        .iter()
                        .filter_map(|argument| match argument {
                            Argument::Type(ty) => ty.concrete().map(|ty| (ty, depth)),
                            Argument::Const(_) => None,
                        }),
                );
                if let Shape::Item(_, signature, ..) = types.get(ty) {
                    work.push((signature, depth));
                }
            }
            _ => {}
        }
        true
    }
}
