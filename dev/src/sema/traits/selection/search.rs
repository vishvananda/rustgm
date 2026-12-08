//! Iterative candidate search; each child proof commits only its resolved goal.
mod allocations;
mod conjunction;
pub(in crate::sema) use conjunction::{Conjunction, prove_conjunction};
mod ambient;
mod asynchronous;
#[cfg(test)]
#[path = "../../../../tests/invariants/auto_cycle_work.rs"]
mod auto_cycle_tests;
mod auto_obligations;
mod automatic_traits;
mod effectful;
pub(in crate::sema) use automatic_traits::predicate as automatic_predicate;
mod builtins;
mod callable_queries;
mod callables;
mod move_formation;
pub(in crate::sema) use move_formation::BodyCopy;
pub(in crate::sema::traits::selection) use move_formation::classify_body_copy;
mod cloning;
mod component_markers;
mod coroutine_inputs;
mod no_drop;
mod pointers;
mod transmutability;
pub(in crate::sema) use cloning::copying_predicate;
pub(in crate::sema) use no_drop::no_drop_predicate;
mod answers;
mod child_proofs;
mod coherence;
mod coinduction;
pub(super) use answers::Answers;
pub(super) use child_proofs::ChildProofs;
#[cfg(test)]
#[path = "../../../../tests/invariants/fn_copying.rs"]
mod fn_copying_tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/relaxed_pinning.rs"]
mod pinning_tests;
mod pointee;
#[cfg(test)]
#[path = "../../../../tests/invariants/proved_rigid_results.rs"]
mod proved_rigid_results;
mod refined_markers;
mod reflected_fields;
#[cfg(test)]
#[path = "../../../../tests/invariants/refutation_layout.rs"]
mod refutation_layout;
pub(in crate::sema) use coherence::{
    NegativePremises, fn_pointer_refutes, may_overlap, may_overlap_with,
};
mod chain;
#[cfg(test)]
#[path = "../../../../tests/invariants/dereference_suffixes.rs"]
mod chain_tests;
pub(in crate::sema) use chain::Chain;
mod completed_proofs;
#[cfg(test)]
#[path = "../../../../tests/invariants/classification_trace.rs"]
pub(crate) mod copy_trace;
mod cparts;
mod destructibility;
#[cfg(test)]
#[path = "../../../../tests/invariants/marker_evidence.rs"]
mod marker_evidence_tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/marker_readiness.rs"]
mod marker_readiness_tests;
mod primitive_methods;
mod sizing_fallback;
mod tuple_role;
mod unsizing;
pub(in crate::sema) use completed_proofs::Reuse;
mod bound_frames;
#[cfg(test)]
#[path = "../../../../tests/invariants/erased_formation.rs"]
mod callable_tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/implementation_conditions.rs"]
mod condition_tests;
pub(super) mod conditions;
mod construction_completion;
mod construction_conditions;
mod continuation;
mod equalities;
#[cfg(test)]
#[path = "../../../../tests/invariants/equality_search.rs"]
mod equality_tests;
mod fallback_hints;
mod feature_conditions;
mod forwarding;
#[cfg(test)]
#[path = "../../../../tests/invariants/forwarded_calls.rs"]
mod forwarding_tests;
mod frames;
mod freezing;
pub(in crate::sema) use freezing::freeze_bound;
pub(in crate::sema) use freezing::object_marker as source_object_marker;
#[cfg(test)]
#[path = "../../../../tests/invariants/selection_headers.rs"]
mod header_tests;
mod input_universe;
mod inputs;
mod mechanical;
mod member_conditions;
mod negative_equalities;
#[cfg(test)]
#[path = "../../../../tests/invariants/formation_clauses.rs"]
mod nominal_tests;
mod normalization;
mod partial;
#[cfg(test)]
#[path = "../../../../tests/invariants/retained_candidates.rs"]
mod partial_tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/pending_closures.rs"]
mod pending_closure_tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/refutation_completion.rs"]
mod refutation_completion;
mod refutations;
pub(in crate::sema) use refutations::Paid;
mod reserved_trials;
mod result_bounds;
#[cfg(test)]
#[path = "../../../../tests/invariants/contract_evidence.rs"]
mod result_tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/reused_selections.rs"]
mod reused_selection_tests;
mod scopes;
#[cfg(test)]
#[path = "../../../../tests/invariants/size_evidence.rs"]
mod size_evidence_tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/size_readiness.rs"]
mod size_tests;
mod sized_obligations;
mod sole_headers;
mod suspension;
#[cfg(test)]
#[path = "../../../../tests/invariants/universal_inference.rs"]
mod universal_inference_tests;
mod wakeups;
#[cfg(test)]
#[path = "../../../../tests/invariants/wf_graph_work.rs"]
mod wf_graph_work;
#[cfg(test)]
#[path = "../../../../tests/invariants/wf_scope_cache.rs"]
mod wf_scope_cache;
pub(in crate::sema) use suspension::{
    Pending, Progress, begin, begin_borrowed, begin_canonical, begin_canonical_counted,
    begin_declaration_counted, begin_executable_counted, begin_projection,
    begin_quantified_borrowed, begin_refining, begin_refining_untouched, begin_scoped_refining,
};
#[cfg(test)]
#[path = "../../../../tests/invariants/universal_premises.rs"]
mod assumption_tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/quantified_obligations.rs"]
mod quantified_tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/proof_cache.rs"]
mod tests;
#[cfg(test)]
#[path = "../../../../tests/invariants/universal_work.rs"]
mod universal_work;
use super::{
    Caller, Context, Declarations, Dependency, Evidence, Goal, Predicate, Selection, Source,
    inference,
};
use crate::types::{infer, outlives::Pair};
use continuation::Query;
use frames::{Frame, Trial};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Absent,
    Deferred,
    Proven(usize),
    Refuted(usize),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum GraphTraversal {
    Ordinary,
    Unique,
}
enum Action {
    Continue,
    Descend,
    Complete(Decision),
    Wait(Dependency),
    Yield,
}
struct Node {
    /// Completed subtree carries no unpaid or private-scope obligations.
    debt_free: bool,
    cycle_dependent: bool,
    provisional_size: bool,
    goal: Predicate,
    source: Option<Source>,
    children: Vec<usize>,
    first: u32,
    end: u32,
    equalities: Vec<Pair>,
    outlives: Vec<Pair>,
    type_outlives: Vec<(super::TypeId, super::RegionId)>,
    sized: Vec<super::TypeId>,
}
struct Search<'a> {
    caller: Caller<'a>,
    query: Query,
}

pub(super) fn prove_checked(
    facts: &mut Declarations,
    context: &mut Context,
    goal: &Goal,
    caller: Caller<'_>,
    availability: super::Availability,
    normalized_inputs: bool,
    reuse: Option<&mut Reuse>,
) -> Result<Selection, super::Failure> {
    let mut first = Frame::new(facts, context, goal, caller.first_region)?;
    if normalized_inputs {
        // The enclosing normalizer owns these input proofs and retains them
        // even when the search discards a candidate or reuses a child result.
        first.normalized_inputs = Some(frames::NormalizedInputs { proof: None });
    }
    let mut search = Search::assuming(&facts.types, caller, availability)
        .map_err(|error| super::Failure::Invalid(error.into()))?;
    // Only completed declaration schemas may support reusable physical conditions.
    if reuse.is_some() && !facts.types.nominal_sizes_sealed() {
        return Err(super::Failure::Invalid(
            "proof reuse requires sealed nominal sizes".into(),
        ));
    }
    let mut reuse = reuse;
    if let Some(reuse) = reuse.as_deref_mut() {
        search.query.reuse = Some(completed_proofs::Active::new(std::mem::take(reuse)));
    }
    let decision = search.run_checked(facts, first);
    if !normalized_inputs && let Ok(decision) = &decision {
        search.query.export_completed(facts, *decision)?;
    }
    if let Some(reuse) = reuse
        && let Some(active) = search.query.reuse.take()
    {
        *reuse = active.reuse;
    }
    let decision = decision?;
    search.result_observed(facts, context, goal, decision, None)
}

impl Search<'_> {
    /// The message boundary that private invariants observe.
    #[cfg(test)]
    fn result(
        self,
        facts: &mut Declarations,
        context: &mut Context,
        goal: &Goal,
        decision: Decision,
    ) -> Result<Selection, String> {
        self.result_observed(facts, context, goal, decision, None)
            .map_err(super::Failure::message)
    }
    fn result_observed(
        mut self,
        facts: &mut Declarations,
        context: &mut Context,
        goal: &Goal,
        decision: Decision,
        mut attempted: Option<&mut usize>,
    ) -> Result<Selection, super::Failure> {
        if let Decision::Proven(root) = decision
            && self.query.universal.is_some()
        {
            let result = self.complete_universal(facts, context, root);
            suspension::observe_work(&mut attempted, self.query.steps);
            result?;
        }
        let (chain, chain_work) = if let Decision::Proven(root) = decision {
            self.selected_chain(facts, root)?
        } else {
            (None, 0)
        };
        suspension::observe_work(&mut attempted, self.query.steps);
        context
            .account_work(self.query.steps.saturating_add(chain_work))
            .map_err(inference)?;
        context
            .account_nested(self.query.nested as usize)
            .map_err(inference)?;
        match decision {
            Decision::Absent => Ok(Selection::Absent),
            Decision::Deferred => Ok(Selection::Deferred),
            Decision::Refuted(root) => {
                let expected = context
                    .resolved_predicate(&mut facts.types, goal)
                    .map_err(inference)?;
                let collected = self.paid_refutation(facts, context, root, expected);
                suspension::observe_work(&mut attempted, self.query.steps);
                let refutation = collected?;
                // External consumers in this first profile cannot pay a scoped
                // negative. Retain its full proof until this explicit boundary.
                if matches!(refutation, super::Refutation::Conditional(_)) {
                    return Err(super::Failure::Conditional(refutation));
                }
                Ok(Selection::Refuted(refutation))
            }
            Decision::Proven(root) => {
                if self.query.universal.is_none() {
                    context
                        .equate_proved_predicate(
                            &mut facts.types,
                            goal,
                            self.query.nodes[root].goal,
                        )
                        .map_err(inference)?;
                }
                let collected =
                    self.pay_extraction(context, |search| search.evidence(facts, root, chain));
                suspension::observe_work(&mut attempted, self.query.steps);
                Ok(Selection::Proven(collected?))
            }
        }
    }
    fn pay_extraction<T>(
        &mut self,
        context: &mut Context,
        collect: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let before = self.query.steps;
        let result = collect(self);
        context
            .account_work(self.query.steps.saturating_sub(before))
            .map_err(inference)?;
        result
    }
    fn charge(&mut self, context: &mut Context) -> Result<(), String> {
        self.account_query_work(std::mem::take(&mut context.steps).saturating_add(1))?;
        self.account_nested_work(context.take_nested())
            .map_err(Into::into)
    }
    fn account_query_work(&mut self, work: usize) -> Result<(), String> {
        self.account_own_work(work).map_err(Into::into)
    }
    fn account_own_work(&mut self, work: usize) -> Result<(), &'static str> {
        self.query.steps = self.query.steps.saturating_add(work);
        self.within_work_budget()
    }
    fn account_nested_work(&mut self, work: usize) -> Result<(), &'static str> {
        self.query.nested = self
            .query
            .nested
            .saturating_add(u32::try_from(work).unwrap_or(u32::MAX));
        self.within_work_budget()
    }
    fn query_work_fits(&self, work: usize) -> bool {
        self.query
            .steps
            .saturating_add(self.query.nested as usize)
            .saturating_add(work)
            <= 1_000_000
    }
    fn within_work_budget(&self) -> Result<(), &'static str> {
        if !self.query_work_fits(0) {
            return Err("trait selection work budget exceeded");
        }
        Ok(())
    }
    fn with_builtins<T>(
        &mut self,
        facts: &mut Declarations,
        action: impl FnOnce(
            &mut crate::sema::nominals::Proof,
            &mut Declarations,
        ) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        self.caller.nesting.nested().checked()?;
        let before = self.query.builtins.own_work();
        let nested = self.query.builtins.nested_work();
        let result = action(&mut self.query.builtins, facts)?;
        let own = self.query.builtins.own_work().saturating_sub(before);
        let work = own.saturating_add(self.query.builtins.nested_work().saturating_sub(nested));
        self.account_nested_work(work)?;
        #[cfg(test)]
        super::record_nested_work(own);
        Ok(result)
    }
    fn remember(
        &mut self,
        facts: &Declarations,
        frame: &Frame,
        decision: Decision,
    ) -> Result<(), String> {
        match decision {
            Decision::Proven(index) => {
                let node = &self.query.nodes[index];
                let goal = node.goal;
                // Ordinary cached answers cannot capture private witnesses or
                // open cycles. Auto proofs can share witnesses in one segment.
                if !node.cycle_dependent && node.first == node.end && self.query.cacheable(index) {
                    self.query.remember(frame.scope, goal, decision);
                }
                if !self.query.nodes[index].provisional_size {
                    let automatic = matches!(
                        goal.bound,
                        crate::types::parameters::predicates::Bound::Auto(_)
                    ) || Self::source_auto_goal(facts, &frame.goal)?;
                    self.query.remember_auto(frame, goal, decision, automatic);
                }
            }
            Decision::Absent
                if frame.cycles == self.query.cycles && frame.sources == frames::Sources::All =>
            {
                // A cycle cutoff is relative to the active proof stack, not a
                // negative fact. Neither it nor any ancestor may cache failure.
                if let Some(goal) = frame.canonical {
                    self.query.remember(frame.scope, goal, decision);
                }
            }
            Decision::Absent | Decision::Deferred | Decision::Refuted(_) => {}
        }
        Ok(())
    }
    fn advance(&mut self, facts: &mut Declarations, frame: &mut Frame) -> Result<Action, String> {
        if frame.forming() {
            return self.advance_formation(facts, frame);
        }
        if frame.pending_headers.is_some() {
            return self.await_header(facts, frame);
        }
        if !frame.started {
            return self.start(facts, frame);
        }
        if frame.normalizing() {
            return self.advance_normalization(facts, frame);
        }
        if frame.language.is_some() {
            return self.complete_callable(facts, frame);
        }
        if frame.equality_hint.is_some() {
            return self.start_equality(facts, frame);
        }
        if frame.goal.builtin_bound().is_some() && !frame.explicit_auto {
            return self.complete_builtin(facts, frame);
        }
        if frame.trial.is_some() {
            return self.advance_trial(facts, frame);
        }
        if let Some(&owner) = frame.candidates.as_slice().get(frame.cursor) {
            frame.cursor += 1;
            if super::refutation::implementation_negative(facts, owner)?
                && frame.canonical.is_none()
            {
                // rustc never assembles a negative impl for a positive goal, so
                // `[?int]: Iterator` has no candidate under core's
                // `impl<T> !Iterator for [T]`. An auto trait's negative impl
                // also suppresses its structural rule, so that goal waits.
                if matches!(
                    frame.goal.builtin_bound(),
                    Some(crate::types::parameters::predicates::Bound::Auto(_))
                ) || Self::source_auto_goal(facts, &frame.goal)?
                {
                    frame.deferred = true;
                }
                return Ok(Action::Continue);
            }
            return self.begin_trial(facts, frame, owner);
        }
        if !frame.deferred
            && frame.selected.is_none()
            && let Some(trial) = frame.partial.take()
        {
            frame.trial = Some(*trial);
            frame.inference = frames::Inference::Committed;
            return Ok(Action::Yield);
        }
        self.language_result(facts, frame)
    }
    fn start(&mut self, facts: &mut Declarations, frame: &mut Frame) -> Result<Action, String> {
        let sizing = Self::source_sizing_kind(facts, &frame.goal)?;
        let unsizing = Self::source_unsizing_kind(facts, &frame.goal)?;
        frame.started = true;
        frame.cycles = self.query.cycles;
        if frame.goal.projection_result().is_some() {
            return self.start_equality(facts, frame);
        }
        if frame.goal.builtin_bound().is_some() {
            if let Some(decision) = self.cached_query(facts, frame)? {
                return Ok(Action::Complete(decision));
            }
            return if let Some(action) = self.start_inputs(facts, frame)? {
                Ok(action)
            } else {
                self.complete_builtin(facts, frame)
            };
        }
        let structural_sized = sizing.is_some()
            && frame
                .inputs
                .context
                .resolved(&mut facts.types, frame.goal.subject())
                .is_ok_and(|ty| facts.types.is_sized(ty) == Some(true));
        let assumed = if frame.sources == frames::Sources::Implementations || structural_sized {
            Ok(None)
        } else {
            self.assume(facts, frame)
        };
        let needs_normalization = match assumed {
            Ok(Some(Action::Complete(Decision::Deferred)))
                if unsizing == Some(crate::support::bindings::LangItem::Unsize) =>
            {
                // No positive selection is possible yet. Still form known peers.
                frame.deferred = true;
                false
            }
            Ok(Some(action)) => return Ok(action),
            Ok(None) => false,
            Err(infer::Error::Normalization) => true,
            Err(error) => return Err(inference(error)),
        };
        if let Some(decision) = self.cached_query(facts, frame)? {
            return Ok(Action::Complete(decision));
        }
        if frame.normalized_inputs.is_none()
            && let Some(action) = self.start_inputs(facts, frame)?
        {
            return Ok(action);
        }
        if needs_normalization {
            return Ok(Action::Complete(Decision::Deferred));
        }
        // The enclosing normalizer already owns projected input evidence. Its
        // opaque result need not expose a head in this fresh inference context.
        let declared = frame.normalized_inputs.is_some()
            || ((!facts.opaques.declarations.is_empty() || facts.types.has_dynamic_shapes())
                && matches!(
                    frame
                        .inputs
                        .context
                        .head(&facts.types, frame.goal.subject())
                        .map_err(inference)?,
                    Some(infer::Constructor::Opaque(..) | infer::Constructor::Dynamic { .. })
                ));
        if declared && let Some(action) = self.derive_result(facts, frame)? {
            return Ok(action);
        }
        // Candidate indexing can reuse the proof lookup's concrete input on
        // this startup path. Normalization and resumed searches use live inputs.
        let resolved = match frame.canonical {
            Some(goal)
                if goal.is_concrete(&facts.types)? && !goal.contains_opaques(&facts.types)? =>
            {
                Some(goal)
            }
            _ => None,
        };
        self.candidates(facts, frame, resolved)
    }
    fn assume(
        &mut self,
        facts: &mut Declarations,
        frame: &mut Frame,
    ) -> Result<Option<Action>, infer::Error> {
        use super::Assumed;
        let first = frame.available_region().max(self.query.allocations.floor());
        match self.caller.assumptions.select_scoped(
            &mut facts.types,
            &mut frame.inputs.context,
            &frame.goal,
            first,
        )? {
            Assumed::Proven(proof) => {
                let goal = frame
                    .inputs
                    .context
                    .resolved_predicate(&mut facts.types, &frame.goal)?;
                self.query
                    .reserve(frame.scope, first..proof.regions.end)
                    .map_err(|_| infer::Error::InvalidIdentity)?;
                let index = self.query.push(
                    Node {
                        debt_free: false,
                        cycle_dependent: false,
                        provisional_size: false,
                        goal,
                        source: Some(Source::assumed(&proof)?),
                        children: Vec::new(),
                        first: frame.first,
                        end: proof.regions.end,
                        equalities: std::mem::take(&mut frame.inputs.context.region_equalities),
                        outlives: Vec::new(),
                        type_outlives: Vec::new(),
                        sized: Vec::new(),
                    },
                    frame.scope,
                    first..proof.regions.end,
                );
                self.query.allocations.record(proof.regions.end);
                return Ok(Some(Action::Complete(Decision::Proven(index))));
            }
            Assumed::Deferred => {
                #[cfg(test)]
                copy_trace::record(|| {
                    format!(
                        "assumed-deferred query={:p} scope={:?} first={first} subject={:?} canonical={:?}",
                        &self.query,
                        frame.scope,
                        frame.goal.subject(),
                        frame.canonical
                    )
                });
                return Ok(Some(Action::Complete(Decision::Deferred)));
            }
            Assumed::Absent => {}
        }
        Ok(None)
    }
    fn candidates(
        &mut self,
        facts: &mut Declarations,
        frame: &mut Frame,
        resolved: Option<Predicate>,
    ) -> Result<Action, String> {
        if let Some(action) = self.prepare_nominal_formation(facts, frame)? {
            return Ok(action);
        }
        if let Some(action) = self.start_callable(facts, frame)? {
            return Ok(action);
        }
        if let Some(action) = self.start_async_callable(facts, frame)? {
            return Ok(action);
        }
        self.implementation_candidates(facts, frame, resolved)
    }
    /// Source and user impls, after any language evidence declined the goal.
    fn implementation_candidates(
        &mut self,
        facts: &mut Declarations,
        frame: &mut Frame,
        resolved: Option<Predicate>,
    ) -> Result<Action, String> {
        if crate::sema::query_census::active() {
            let context = &mut frame.inputs.context;
            crate::sema::query_census::lookup(&facts.types, context, &frame.goal);
        }
        let Some(registry) = &mut facts.generics.implementations else {
            return self.language_result(facts, frame);
        };
        let candidates = registry
            .candidates_for(
                &mut facts.types,
                &mut frame.inputs.context,
                &frame.goal,
                self.query.availability,
                self.query.purpose,
                resolved,
            )
            .map_err(inference)?;
        // A census lookahead after unfinished validation must not read the
        // validated subset as the complete inventory: if an impl that could
        // apply was never validated, the selection depends on that impl. The
        // re-query's only side effect is a deliberate second work charge,
        // under partial_epoch only.
        if facts.generics.partial_epoch
            && self.query.availability == super::Availability::Validated
            && matches!(
                candidates,
                crate::sema::traits::implementations::Candidates::Ready(_)
            )
            && !matches!(
                registry
                    .candidates_for(
                        &mut facts.types,
                        &mut frame.inputs.context,
                        &frame.goal,
                        super::Availability::Executable,
                        self.query.purpose,
                        resolved,
                    )
                    .map_err(inference)?,
                crate::sema::traits::implementations::Candidates::Ready(_)
            )
        {
            return Err(crate::sema::census::PARTIAL_EPOCH.into());
        }
        #[cfg(test)]
        self.query.candidate_lists.push(match &candidates {
            crate::sema::traits::implementations::Candidates::Ready(owners) => {
                owners.as_slice().len()
            }
            crate::sema::traits::implementations::Candidates::Pending(owners)
            | crate::sema::traits::implementations::Candidates::Unvalidated(owners) => owners.len(),
        });
        match candidates {
            crate::sema::traits::implementations::Candidates::Ready(owners) => {
                frame.candidates = owners;
                Ok(Action::Continue)
            }
            crate::sema::traits::implementations::Candidates::Pending(owners)
            | crate::sema::traits::implementations::Candidates::Unvalidated(owners) => {
                frame.pending_headers = Some(owners.into_iter());
                self.await_header(facts, frame)
            }
        }
    }
    fn cached_query(
        &mut self,
        facts: &mut Declarations,
        frame: &mut Frame,
    ) -> Result<Option<Decision>, String> {
        match frame
            .inputs
            .context
            .resolved_predicate(&mut facts.types, &frame.goal)
        {
            Ok(goal) => {
                frame.canonical = Some(goal);
                // A marker on a type with no contextual lifetimes has the same
                // proof in every nested universe of this immutable caller.
                if matches!(
                    goal.bound,
                    crate::types::parameters::predicates::Bound::Auto(_)
                ) && facts.types.needs_region_context(goal.ty) == Some(false)
                {
                    frame.scope = self.query.input_scope();
                }
                if frame.sources == frames::Sources::All {
                    if let Some(decision) = self.query.completed(frame.scope, goal) {
                        self.query.reused |= matches!(decision, Decision::Proven(_));
                        return Ok(Some(decision));
                    }
                    if let Some(decision) = self.query.reuse_completed(facts, frame, goal)? {
                        return Ok(Some(decision));
                    }
                } else if frame.sources == frames::Sources::Implementations
                    && let Some(Decision::Proven(index)) = self.query.completed(frame.scope, goal)
                    && matches!(
                        self.query.nodes[index].source,
                        Some(Source::Implementation { .. })
                    )
                {
                    // Member inputs share an already completed implementation
                    // in this same caller scope. Caller-only and absent answers
                    // cannot answer an implementation-first normalization query.
                    self.query.reused = true;
                    return Ok(Some(Decision::Proven(index)));
                }
                if matches!(
                    goal.bound,
                    crate::types::parameters::predicates::Bound::Auto(_)
                ) || Self::source_auto_goal(facts, &frame.goal)?
                {
                    return self.auto_cycle(facts, frame, goal);
                }
                if let Some(decision) = self.answer(facts, frame, goal)? {
                    return Ok(Some(decision));
                }
                let (key, work) = facts.types.shape_key(goal)?;
                frame.inputs.context.account_work(work).map_err(inference)?;
                if !self.query.active.insert(key) {
                    self.query.cycles += 1;
                    return Ok(Some(Decision::Absent));
                }
                frame.key = Some(key);
                self.begin_answer(facts, frame);
            }
            Err(infer::Error::Unresolved) => {}
            Err(error) => return Err(inference(error)),
        }
        Ok(None)
    }
    fn accept(
        &mut self,
        facts: &mut Declarations,
        frame: &mut Frame,
        child: &mut Frame,
        decision: Decision,
    ) -> Result<(), String> {
        let decision = self.accept_negative(facts, decision)?;
        if !matches!(decision, Decision::Proven(_)) {
            self.query.invalidate_auto(frame);
        }
        if frame.forming() {
            return Self::accept_formation(frame, decision);
        }
        if frame.normalizing() {
            return self.accept_normalization(facts, frame, decision);
        }
        if matches!(
            frame.language.as_deref(),
            Some(
                mechanical::Pending::Async(_)
                    | mechanical::Pending::Scoped(_)
                    | mechanical::Pending::Result(_)
            )
        ) {
            return Self::accept_scoped_callable(frame, decision);
        }
        if matches!(
            frame.language.as_deref(),
            Some(mechanical::Pending::Components(_))
        ) {
            return self.accept_component_marker(facts, frame, decision);
        }
        if matches!(
            frame.language.as_deref(),
            Some(mechanical::Pending::Unsize(_))
        ) {
            return self.accept_unsizing(facts, frame, child, decision);
        }
        if matches!(
            frame.language.as_deref(),
            Some(mechanical::Pending::Forward(_))
        ) {
            return self.accept_forwarding(facts, frame, decision);
        }
        if frame.storage.is_some() {
            return self.accept_storage(frame, decision);
        }
        if frame.autos.is_some() {
            return self.accept_auto(frame, decision);
        }
        let trial = frame
            .trial
            .as_mut()
            .ok_or("missing parent trait candidate")?;
        if trial
            .instance
            .quantified
            .as_ref()
            .is_some_and(|conditions| conditions.waiting())
        {
            return self.accept_condition(frame, decision);
        }
        self.accept_trial_condition(facts, frame, decision)
    }

    fn accept_trial_condition(
        &mut self,
        facts: &mut Declarations,
        frame: &mut Frame,
        decision: Decision,
    ) -> Result<(), String> {
        let trial = frame
            .trial
            .as_mut()
            .ok_or("missing parent trait candidate")?;
        let index = *trial
            .pending
            .get(trial.cursor)
            .ok_or("missing pending trait condition")?;
        trial.cursor += 1;
        match decision {
            Decision::Absent => {
                self.charge(&mut trial.inputs.context)?;
                frame.trial = None;
            }
            Decision::Deferred => {
                self.query
                    .publication
                    .observe(trial.defer_condition(facts, index, true)?);
            }
            Decision::Refuted(_) => return Err("negative child was not classified".into()),
            Decision::Proven(node) => {
                trial
                    .inputs
                    .context
                    .equate_proved_predicate(
                        &mut facts.types,
                        &trial.instance.goals[index],
                        self.query.nodes[node].goal,
                    )
                    .map_err(inference)?;
                if self.query.nodes[node].first != self.query.nodes[node].end {
                    trial.end = trial.end.max(self.query.nodes[node].end);
                }
                trial.children.push(node);
                trial.complete_condition(index)?;
                self.charge(&mut trial.inputs.context)?;
            }
        }
        Ok(())
    }
    fn evidence(
        &mut self,
        facts: &mut Declarations,
        root: usize,
        chain: Option<Box<Chain>>,
    ) -> Result<Evidence, String> {
        let source = self.query.nodes[root]
            .source
            .clone()
            .ok_or("missing selected trait evidence")?;
        let mut evidence = Evidence {
            completion: super::Completion::new(
                self.query.nodes[root].provisional_size,
                self.query.builtins.take_sizes(),
                chain,
            ),
            source,
            proof: std::mem::replace(
                &mut self.query.allocations,
                allocations::Allocations::new(1),
            )
            .finish(self.query.nodes[root].end),
            sized: Vec::new(),
        };
        self.collect_graph(
            facts,
            ([root], GraphTraversal::Ordinary),
            None,
            &mut evidence.proof,
            &mut evidence.sized,
            None,
        )?;
        Ok(evidence)
    }
    /// With `meta_sized`, the Sized debts of each node an assumed `MetaSized`
    /// premise proved move there. Without it they remain ordinary Sized debts.
    fn collect_graph(
        &mut self,
        facts: &mut Declarations,
        roots: (impl IntoIterator<Item = usize>, GraphTraversal),
        negative: Option<(crate::resolve::model::DefId, crate::types::GenericArgs)>,
        proof: &mut super::Obligations,
        sized: &mut Vec<super::TypeId>,
        mut meta_sized: Option<&mut Vec<super::TypeId>>,
    ) -> Result<(), String> {
        let mut scopes = self.query.scopes.take();
        let (roots, traversal) = roots;
        let mut work: Vec<_> = roots.into_iter().collect();
        let mut visited = (traversal == GraphTraversal::Unique || self.query.reused)
            .then(|| vec![false; self.query.nodes.len()]);
        while let Some(index) = work.pop() {
            if let Some(visited) = &mut visited {
                if visited[index] {
                    continue;
                }
                visited[index] = true;
            }
            let node = &mut self.query.nodes[index];
            match (node.source.as_ref(), negative) {
                (Some(Source::Implementation { owner, arguments }), Some(expected))
                    if (*owner, *arguments) == expected =>
                {
                    if !super::refutation::implementation_negative(facts, *owner)? {
                        return Err("negative extraction lost its actual owner polarity".into());
                    }
                }
                _ => super::refutation::require_positive_source(facts, node.source.as_ref())?,
            }
            work.extend(std::mem::take(&mut node.children));
            let retained = sized.len();
            if let Some(scopes) = &mut scopes {
                scopes.collect(index, node, proof, sized)?;
            } else {
                proof.equalities.append(&mut node.equalities);
                proof.outlives.append(&mut node.outlives);
                proof.types.append(&mut node.type_outlives);
                sized.append(&mut node.sized);
            }
            if let Some(meta_sized) = meta_sized.as_deref_mut()
                && self
                    .query
                    .negative_sizing
                    .as_ref()
                    .is_some_and(|sizing| sizing.debt(index))
            {
                meta_sized.extend(sized.drain(retained..));
            }
        }
        if let Some(scopes) = scopes {
            scopes.finish(&mut facts.types, proof, |work| self.account_own_work(work))?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub(in crate::sema) const fn callable_layouts() -> (usize, usize) {
    (size_of::<Frame>(), size_of::<mechanical::Pending>())
}

#[cfg(test)]
pub(in crate::sema) const fn specialization_layouts() -> (usize, usize, usize) {
    (
        size_of::<Frame>(),
        size_of::<Node>(),
        size_of::<normalization::Normalization>(),
    )
}

#[cfg(test)]
#[test]
fn pointee_source_layouts_are_observed() {
    let source = Source::Builtin;
    let retained = source.clone();
    assert!(matches!(
        (source, retained),
        (Source::Builtin, Source::Builtin)
    ));
    eprintln!(
        "Pointee source current Source={} SourceAlign={} OptionalSource={} Evidence={} Frame={} Node={} Normalization={} ProjectionQuery={} SearchQuery={}",
        size_of::<Source>(),
        align_of::<Source>(),
        size_of::<Option<Source>>(),
        size_of::<super::Evidence>(),
        size_of::<Frame>(),
        size_of::<Node>(),
        size_of::<normalization::Normalization>(),
        size_of::<crate::sema::nominals::traits::normal_form::Query>(),
        size_of::<continuation::Query>(),
    );
}
