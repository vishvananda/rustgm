//! Canonical declaration goals enter inference only after their outer binder becomes free.
mod conjunction;
pub(in crate::sema::nominals) use conjunction::{Completion, supported as conjunction_supported};
pub(in crate::sema) mod normal_form;
mod normalization;
mod quantified;
pub(in crate::sema) use quantified::{Goal as QuantifiedGoal, Queries as QuantifiedQueries};
mod decide;
mod opening;
pub(crate) use decide::Decision;
mod shape_normalization;
mod term_normalization;
use crate::{
    sema::{
        model::Declarations,
        traits::{
            assumptions::Assumptions, implementations::Availability, obligations::Obligations,
            selection,
        },
    },
    types::{
        RegionId,
        infer::{Context, Instantiation},
        parameters::{clauses::Clause, environment::Environment, predicates::Predicate},
        substitute,
    },
};
use opening::Opening;
use std::sync::Arc;

#[cfg(test)]
thread_local! {
    /// Normalizations that size proofs started on this thread: premise-less
    /// first, then under a placeholder set.
    static SIZE_NORMALIZATIONS: std::cell::Cell<[usize; 2]> = const { std::cell::Cell::new([0; 2]) };
}
#[cfg(test)]
fn count_size_normalization(premised: bool) {
    SIZE_NORMALIZATIONS.with(|cell| {
        let mut counts = cell.get();
        counts[usize::from(premised)] += 1;
        cell.set(counts);
    });
}
/// Normalizations that size proofs have started on this thread: premise-less
/// first, then under a placeholder set.
#[cfg(test)]
pub(in crate::sema) fn size_normalizations() -> [usize; 2] {
    SIZE_NORMALIZATIONS.with(std::cell::Cell::get)
}

enum CopyFailure {
    Ordinary(&'static str),
    Pending(selection::Dependency),
    Prepared(crate::sema::dispatch::Failure),
}
const PENDING_DECLARATIONS: &str = "canonical trait selection requires pending declarations";
/// An Executable selection either fails with its actual cause or names the one
/// queued declaration fact it awaits; pending is never converted to absence.
#[derive(Clone, Copy)]
pub(crate) enum Waiting {
    Failed(&'static str),
    Pending(selection::Dependency),
}
impl From<&'static str> for Waiting {
    fn from(message: &'static str) -> Self {
        Self::Failed(message)
    }
}
impl Waiting {
    pub(crate) const fn message(self) -> &'static str {
        match self {
            Self::Failed(message) => message,
            Self::Pending(_) => PENDING_DECLARATIONS,
        }
    }
}
impl From<&'static str> for CopyFailure {
    fn from(message: &'static str) -> Self {
        Self::Ordinary(message)
    }
}

pub(crate) struct State {
    reusable: [Option<Box<selection::Reuse>>; 2],
    normalized: crate::support::hash::HashMap<crate::types::TypeId, crate::types::TypeId>,
    assumptions: Assumptions,
    environment: Option<Arc<Environment>>,
    context: Context,
    fold: Option<substitute::Bound>,
    obligations: Obligations,
    sized: Vec<crate::types::TypeId>,
    retain_sized: bool,
    provisional_size: bool,
    availability: Availability,
    quantified: Option<Box<quantified::Queries>>,
    terms: Option<Box<term_normalization::Terms>>,
    shapes: Option<Box<shape_normalization::Sizes>>,
    /// A negative coherence query's other-header sizing premises, for every
    /// search and normalization this State starts; see
    /// [`selection::Caller::placeholders`].
    placeholders: Option<crate::types::parameters::shape::Placeholders>,
    /// The level of the proof that owns this State; every search and
    /// normalization it starts is nested below it.
    nesting: selection::Nesting,
}
pub(crate) struct Projected {
    pub learned: Option<Box<crate::sema::nominals::sizes::Learned>>,
    pub work: usize,
    pub provisional_size: bool,
    pub source: Option<selection::Source>,
    pub resolution: Option<substitute::Resolution>,
    pub proof: Obligations,
    pub sized: Vec<crate::types::TypeId>,
    /// Member inputs in the retained selection proof's lifetime namespace.
    pub family: crate::types::GenericArgs,
}
impl State {
    pub(super) fn mapped_exact_member(
        &mut self,
        facts: &mut Declarations,
        predicate: Predicate,
    ) -> Result<bool, &'static str> {
        self.assumptions
            .mapped_exact_member(&mut facts.types, &mut self.context, predicate)
            .map_err(|error| {
                crate::sema::census::fold_cause(
                    &error,
                    "mapped caller membership work exhausted",
                    "invalid mapped caller membership",
                )
            })
    }

    pub(super) fn append_proof(&mut self, proof: Obligations) -> Result<(), &'static str> {
        self.obligations.extend(proof)
    }
    pub(super) const fn region_frontier(&self) -> u32 {
        self.obligations.regions.end
    }
    pub(crate) const fn selection_steps(&self) -> usize {
        self.context.steps
    }
    pub(in crate::sema) const fn nested_work(&self) -> usize {
        self.context.nested()
    }

    pub(in crate::sema::nominals) fn for_builtin(
        facts: &mut Declarations,
        environment: Option<Arc<Environment>>,
        scope: Option<(u32, u32)>,
        availability: Availability,
    ) -> Result<Self, &'static str> {
        let mut state = Self::new(facts, environment, scope)?;
        state.availability = availability;
        Ok(state)
    }
    pub(crate) fn instance(
        facts: &mut Declarations,
        universals: u32,
    ) -> Result<Self, &'static str> {
        Self::instance_at(facts, universals, 1)
    }

    /// Keep an independent validated selection after the actual caller's last
    /// allocation. Its returned proof still owns all new IDs and every debt.
    pub(crate) fn instance_at(
        facts: &mut Declarations,
        universals: u32,
        first: u32,
    ) -> Result<Self, &'static str> {
        let mut state = Self::new(facts, None, Some((universals, first)))?;
        state.availability = Availability::Validated;
        Ok(state)
    }

    pub(crate) fn body(
        facts: &mut Declarations,
        environment: Option<Arc<Environment>>,
        universals: u32,
        first: u32,
    ) -> Result<Self, &'static str> {
        let mut state = Self::scoped(facts, environment, Some((universals, first)), Opening::Body)?;
        state.availability = Availability::Executable;
        Ok(state)
    }

    /// A completed absence may classify a move; pending proof cannot do so.
    pub(crate) fn copy_decision(
        &mut self,
        facts: &mut Declarations,
        predicate: Predicate,
    ) -> Result<bool, &'static str> {
        self.copy_decision_using(facts, predicate, None)
            .map_err(|error| match error {
                CopyFailure::Ordinary(message) => message,
                CopyFailure::Pending(_) => PENDING_DECLARATIONS,
                CopyFailure::Prepared(_) => {
                    "source Copy preparation requires its actual selected service"
                }
            })
    }
    /// A declaration-time constant waits for the named fact and then repeats
    /// this same caller-scoped decision.
    pub(crate) fn copy_decision_waiting(
        &mut self,
        facts: &mut Declarations,
        predicate: Predicate,
    ) -> Result<bool, Waiting> {
        self.copy_decision_using(facts, predicate, None)
            .map_err(|error| match error {
                CopyFailure::Ordinary(message) => Waiting::Failed(message),
                CopyFailure::Pending(dependency) => Waiting::Pending(dependency),
                CopyFailure::Prepared(_) => {
                    Waiting::Failed("source Copy preparation requires its actual selected service")
                }
            })
    }
    pub(crate) fn prove_prepared(
        &mut self,
        facts: &mut Declarations,
        predicate: Predicate,
        preparation: &mut dyn crate::sema::dispatch::Preparation,
    ) -> Result<bool, crate::sema::dispatch::Failure> {
        self.copy_decision_using(facts, predicate, Some(preparation))
            .map_err(|error| match error {
                CopyFailure::Ordinary(message) => message.into(),
                CopyFailure::Pending(_) => PENDING_DECLARATIONS.into(),
                CopyFailure::Prepared(error) => error,
            })
    }
    fn copy_decision_using(
        &mut self,
        facts: &mut Declarations,
        predicate: Predicate,
        preparation: Option<&mut dyn crate::sema::dispatch::Preparation>,
    ) -> Result<bool, CopyFailure> {
        #[cfg(test)]
        let original = predicate;
        let fold = self
            .fold
            .as_mut()
            .ok_or("source Copy requires a scoped proof")?;
        let before = fold.steps;
        let predicate = fold.predicate(&mut facts.types, predicate)?;
        self.context
            .account_work(fold.steps.saturating_sub(before))
            .map_err(|_| "source Copy proof work exhausted")?;
        let caller = selection::Caller {
            assumptions: &self.assumptions,
            environment: self.environment.as_ref(),
            first_region: self.obligations.regions.end,
            retain_sized: false,
            nesting: self.nesting.nested(),
            placeholders: self.placeholders.as_ref(),
        };
        #[cfg(test)]
        selection::copy_trace::record_checked(|| {
            let clauses = self.environment.as_ref().and_then(|environment| {
                environment
                    .trait_clauses()
                    .ok()
                    .map(|clauses| clauses.take(65).collect::<Vec<_>>())
            });
            if clauses.as_ref().is_some_and(|clauses| clauses.len() > 64) {
                return None;
            }
            Some(format!(
                "copy-owner original={original:?} folded={predicate:?} environment={:?} validated={} frontier={} regions={:?} steps={} clauses={clauses:?}",
                self.environment.as_ref().map(Arc::as_ptr),
                self.availability != Availability::Declarations,
                caller.first_region,
                self.obligations.regions,
                self.context.steps
            ))
        });
        let mut substitution = Instantiation::new(&mut self.context, &facts.types, &[])
            .map_err(|_| "invalid declaration trait instantiation")?;
        let goal = self
            .context
            .instantiate_predicate(&mut facts.types, predicate, &mut substitution)
            .map_err(|_| "invalid declaration trait goal")?;
        let selected = if let Some(preparation) = preparation {
            selection::select_prepared(facts, &mut self.context, &goal, &caller, preparation)
                .map(selection::BodyCopy::Selection)
                .map_err(CopyFailure::Prepared)?
        } else {
            let selected = if self.availability == Availability::Executable {
                selection::classify_body_copy(facts, &mut self.context, &goal, caller)
                    .map_err(|failure| executable_waiting(facts, failure))
            } else {
                match self.availability {
                    Availability::Declarations => {
                        selection::select_declaration(facts, &mut self.context, &goal, caller)
                    }
                    _ => selection::select(facts, &mut self.context, &goal, caller),
                }
                .map(selection::BodyCopy::Selection)
                .map_err(|error| declaration_waiting(&error))
            };
            selected.map_err(|waiting| match waiting {
                Waiting::Failed(message) => CopyFailure::Ordinary(message),
                Waiting::Pending(dependency) => CopyFailure::Pending(dependency),
            })?
        };
        let selected = match selected {
            selection::BodyCopy::Selection(selected) => selected,
            selection::BodyCopy::MoveWithFormation(proof) => {
                self.append_proof(proof)?;
                return Ok(false);
            }
        };
        #[cfg(test)]
        selection::copy_trace::record(|| {
            format!(
                "copy-classification goal={predicate:?} subject={:?} deferred={} absent={}",
                facts.types.kind(predicate.ty),
                matches!(selected, selection::Selection::Deferred),
                matches!(selected, selection::Selection::Absent)
            )
        });
        match selected {
            selection::Selection::Deferred => Err(CopyFailure::Ordinary(
                "source Copy selection is still pending",
            )),
            selected => self
                .accept_selection(selected)
                .map(|source| source.is_some())
                .map_err(CopyFailure::Ordinary),
        }
    }

    pub fn new(
        facts: &mut Declarations,
        environment: Option<Arc<Environment>>,
        scope: Option<(u32, u32)>,
    ) -> Result<Self, &'static str> {
        Self::scoped(facts, environment, scope, Opening::Declaration)
    }

    pub(super) fn new_counted(
        facts: &mut Declarations,
        environment: Option<Arc<Environment>>,
        work: &mut usize,
    ) -> Result<Self, &'static str> {
        Self::scoped_counted(facts, environment, None, Opening::Declaration, Some(work))
    }

    fn scoped(
        facts: &mut Declarations,
        environment: Option<Arc<Environment>>,
        scope: Option<(u32, u32)>,
        opening: Opening,
    ) -> Result<Self, &'static str> {
        Self::scoped_counted(facts, environment, scope, opening, None)
    }

    fn scoped_counted(
        facts: &mut Declarations,
        environment: Option<Arc<Environment>>,
        scope: Option<(u32, u32)>,
        opening: Opening,
        work: Option<&mut usize>,
    ) -> Result<Self, &'static str> {
        let mut obligations = Obligations::new(scope.map_or(1, |(_, first)| first));
        let mut context = Context::default();
        let mut fold = None;
        let mut environment = environment;
        if let Some((count, first)) = scope {
            let end = first
                .checked_add(count)
                .filter(|end| *end < 0x8000_0000)
                .ok_or("declaration region identity space exhausted")?;
            if first == 0 {
                return Err("declaration proof requires a free region allocator");
            }
            let regions: Vec<_> = (first..end).map(RegionId).collect();
            for (slot, &region) in regions.iter().enumerate() {
                let slot = u16::try_from(slot).map_err(|_| "too many declaration lifetimes")?;
                obligations
                    .equalities
                    .push((region, RegionId::bound(0, slot)?));
            }
            obligations.regions.end = end;
            let mut substitution = opening.fold(
                environment.as_ref(),
                regions,
                &mut context,
                &mut obligations,
            )?;
            if let Some(env) = environment {
                environment = Some(Arc::new(
                    env.substitute_regions(&mut facts.types, &mut substitution)?,
                ));
            }
            context
                .account_work(substitution.steps)
                .map_err(|_| "declaration proof work exhausted")?;
            fold = Some(substitution);
        }
        let mut construction_work = 0;
        let assumptions = if let Some(work) = work {
            let result = Assumptions::from_environment_counted(
                &facts.types,
                environment.as_deref(),
                &mut construction_work,
            );
            *work = work.saturating_add(construction_work);
            result
        } else {
            Assumptions::from_environment(&facts.types, environment.as_deref()).map(
                |(value, steps)| {
                    construction_work = steps;
                    value
                },
            )
        };
        context
            .account_work(construction_work)
            .map_err(|_| "declaration assumption work exhausted")?;
        let assumptions = assumptions?;
        Ok(Self {
            reusable: [None, None],
            normalized: crate::support::hash::HashMap::default(),
            assumptions,
            environment,
            context,
            fold,
            obligations,
            sized: Vec::new(),
            retain_sized: false,
            provisional_size: false,
            availability: Availability::Declarations,
            quantified: None,
            terms: None,
            shapes: None,
            placeholders: None,
            nesting: selection::Nesting::ROOT,
        })
    }

    /// The premises of the placeholder proof that owns this State; a State of
    /// any other proof has none. They are installed once, before the State
    /// caches any work: no set, empty set or none replaces them afterwards.
    pub(in crate::sema) fn assume_placeholders(
        &mut self,
        placeholders: Option<crate::types::parameters::shape::Placeholders>,
    ) -> Result<(), &'static str> {
        if placeholders.is_some() && self.environment.is_some() {
            return Err("placeholder premises require a premise-less trait proof");
        }
        if self.placeholders.is_some() || self.caches_work() {
            return Err(crate::sema::nominals::PLACEHOLDER_REINSTALL);
        }
        self.placeholders = placeholders;
        Ok(())
    }
    /// The level of the proof that owns this State: a builtin proof's or a
    /// normal-form query's.
    pub(in crate::sema) const fn nest_at(&mut self, nesting: selection::Nesting) {
        self.nesting = nesting;
    }
    /// Whether a reuse slot, a normal form or a nested query holds work that
    /// was computed under this State's premises.
    pub(super) fn caches_work(&self) -> bool {
        self.reusable.iter().any(Option::is_some)
            || !self.normalized.is_empty()
            || self.quantified.is_some()
            || self.terms.is_some()
            || self.shapes.is_some()
    }
    #[cfg(test)]
    pub(super) fn placeholders(&self) -> Option<&crate::types::parameters::shape::Placeholders> {
        self.placeholders.as_ref()
    }

    pub fn prove(
        &mut self,
        facts: &mut Declarations,
        requirement: Predicate,
        closed: bool,
    ) -> Result<bool, &'static str> {
        self.prove_clause(facts, Clause::Predicate(requirement), closed)
    }

    /// Quantified selection retains a universal proof scope; success still needs
    /// the caller's final directed lifetime proof, just like an ordinary premise.
    pub fn prove_clause(
        &mut self,
        facts: &mut Declarations,
        requirement: Clause,
        closed: bool,
    ) -> Result<bool, &'static str> {
        let requirement = match requirement {
            Clause::UnstableFeature(id) => {
                let work = std::cell::Cell::new(0_usize);
                let result = facts.prove_feature(
                    id,
                    if closed {
                        None
                    } else {
                        self.environment.as_deref()
                    },
                    &|steps, _| {
                        work.set(work.get().saturating_add(steps));
                        Ok(())
                    },
                );
                self.context
                    .account_work(work.get())
                    .map_err(|_| "feature proof work exhausted")?;
                return result;
            }
            Clause::Predicate(predicate) => predicate,
            Clause::ForAll(id) => return self.prove_quantified(facts, id, closed),
        };
        let Some(fold) = &mut self.fold else {
            return self
                .assumptions
                .prove_canonical(&mut facts.types, &mut self.context, requirement)
                .map(|evidence| evidence.is_some())
                .map_err(|error| {
                    crate::sema::census::fold_cause(
                        &error,
                        "nominal trait proof work exhausted",
                        "invalid nominal trait proof",
                    )
                });
        };
        let before = fold.steps;
        let requirement = fold.predicate(&mut facts.types, requirement)?;
        self.context
            .account_work(fold.steps.saturating_sub(before))
            .map_err(|_| "declaration proof work exhausted")?;
        self.select_opened(facts, requirement, closed, false)
            .map(|source| source.is_some())
    }

    pub(in crate::sema) fn prove_equality(
        &mut self,
        facts: &mut Declarations,
        mut predicate: Predicate,
        closed: bool,
    ) -> Result<bool, &'static str> {
        use crate::types::{lifetime_proof::ScopeId, parameters::predicates::Bound};
        if self.placeholders.is_some() {
            return Err(crate::sema::nominals::PLACEHOLDER_EQUALITY_FENCE);
        }
        let Some(fold) = &mut self.fold else {
            return Err("associated equality requires an explicit declaration proof scope");
        };
        let before = fold.steps;
        predicate = fold.predicate(&mut facts.types, predicate)?;
        self.context
            .account_work(fold.steps.saturating_sub(before))
            .map_err(|_| "equality proof work exhausted")?;
        let Bound::ProjectionEqual(result) = predicate.bound else {
            return Err("expected an associated equality obligation");
        };
        let environment = if closed {
            None
        } else {
            self.environment.as_ref()
        };
        let mut normalized = [predicate.ty, result];
        for ty in &mut normalized {
            let (value, steps) = crate::sema::projections::normalize(
                facts,
                environment,
                &mut self.obligations,
                ScopeId::ROOT,
                *ty,
                self.availability,
            )?;
            *ty = value;
            self.context
                .account_work(steps)
                .map_err(|_| "equality normalization work exhausted")?;
        }
        match self
            .context
            .equate_normal_forms(&mut facts.types, normalized[0], normalized[1])
        {
            Ok(()) => Ok(true),
            Err(
                crate::types::infer::Error::Mismatch | crate::types::infer::Error::Normalization,
            ) => Ok(false),
            Err(error) => Err(crate::sema::census::fold_cause(
                &error,
                "associated equality proof work exhausted",
                "invalid associated equality proof",
            )),
        }
    }

    fn select_opened(
        &mut self,
        facts: &mut Declarations,
        requirement: Predicate,
        closed: bool,
        normalized_inputs: bool,
    ) -> Result<Option<selection::Source>, &'static str> {
        let empty = Assumptions::default();
        let caller = selection::Caller {
            assumptions: if closed { &empty } else { &self.assumptions },
            environment: if closed {
                None
            } else {
                self.environment.as_ref()
            },
            first_region: self.obligations.regions.end,
            retain_sized: self.retain_sized,
            nesting: self.nesting.nested(),
            // A closed requirement mentions no parameter, so its reuse slot
            // stays shared and premise-independent.
            placeholders: if closed {
                None
            } else {
                self.placeholders.as_ref()
            },
        };
        let reuse = &mut self.reusable[usize::from(closed)];
        if reuse.is_none()
            && facts.types.nominal_sizes_sealed()
            && selection::Reuse::needed(facts, requirement)?
        {
            *reuse = Some(Box::default());
        }
        let selected = select_requirement(
            facts,
            &mut self.context,
            requirement,
            caller,
            self.availability,
            normalized_inputs,
            reuse.as_deref_mut(),
        )?;
        self.accept_selection(selected)
    }

    fn accept_selection(
        &mut self,
        selected: selection::Selection,
    ) -> Result<Option<selection::Source>, &'static str> {
        match selected {
            selection::Selection::Proven(mut evidence) => {
                let source = evidence.source.clone();
                self.provisional_size |= evidence.completion.provisional();
                self.sized.append(&mut evidence.sized);
                self.retain_sizes(evidence.completion.take_sizes())?;
                self.obligations.append(evidence)?;
                Ok(Some(source))
            }
            selection::Selection::Refuted(refutation) => {
                refutation.reject()?;
                Ok(None)
            }
            selection::Selection::Absent | selection::Selection::Deferred => Ok(None),
        }
    }

    pub fn finish(mut self) -> Obligations {
        self.obligations
            .equalities
            .append(&mut self.context.region_equalities);
        self.obligations
    }
}

fn select_requirement(
    facts: &mut Declarations,
    context: &mut Context,
    requirement: Predicate,
    caller: selection::Caller<'_>,
    availability: Availability,
    normalized_inputs: bool,
    reuse: Option<&mut selection::Reuse>,
) -> Result<selection::Selection, &'static str> {
    select_requirement_waiting(
        facts,
        context,
        requirement,
        caller,
        availability,
        normalized_inputs,
        reuse,
    )
    .map_err(Waiting::message)
}
fn select_requirement_waiting(
    facts: &mut Declarations,
    context: &mut Context,
    requirement: Predicate,
    caller: selection::Caller<'_>,
    availability: Availability,
    normalized_inputs: bool,
    reuse: Option<&mut selection::Reuse>,
) -> Result<selection::Selection, Waiting> {
    if let Some(selected) = reuse
        .as_ref()
        .map(|reuse| reuse.selection(facts, requirement, caller.first_region))
        .transpose()
        .map_err(|_| "completed declaration proof has invalid source provenance")?
        .flatten()
    {
        context
            .account_work(1)
            .map_err(|_| "completed declaration proof work exhausted")?;
        return Ok(selected);
    }
    let mut substitution = Instantiation::new(context, &facts.types, &[])
        .map_err(|_| "invalid declaration trait instantiation")?;
    let goal = context
        .instantiate_predicate(&mut facts.types, requirement, &mut substitution)
        .map_err(|_| "invalid declaration trait goal")?;
    let selected = if let Some(reuse) = reuse {
        selection::select_reusing(
            facts,
            context,
            &goal,
            caller,
            (availability, normalized_inputs),
            reuse,
        )
    } else {
        match (normalized_inputs, availability) {
            (true, availability) => {
                selection::select_normalized(facts, context, &goal, caller, availability)
            }
            (false, Availability::Declarations) => {
                selection::select_declaration(facts, context, &goal, caller)
            }
            (false, Availability::Validated) => selection::select(facts, context, &goal, caller),
            (false, Availability::Executable) => {
                return selection::select_available_checked(
                    facts,
                    context,
                    &goal,
                    caller,
                    availability,
                )
                .map_err(|failure| executable_waiting(facts, failure));
            }
        }
    };
    selected.map_err(|error| declaration_waiting(&error))
}

fn executable_waiting(facts: &Declarations, failure: selection::Failure) -> Waiting {
    match failure {
        selection::Failure::Pending(
            dependency @ selection::Dependency::ImplementationValidated(owner),
        ) => match facts
            .generics
            .implementations
            .as_ref()
            .map_or(Ok(false), |r| r.early_unavailable(&facts.types, owner))
        {
            Ok(true) => {
                Waiting::Failed("implementation validation is outside the early scalar profile")
            }
            Ok(false) => Waiting::Pending(dependency),
            Err(error) => Waiting::Failed(error),
        },
        selection::Failure::Pending(dependency) => Waiting::Pending(dependency),
        failure @ (selection::Failure::Invalid(_) | selection::Failure::Conditional(_)) => {
            if let selection::Failure::Invalid(message) = &failure {
                eprintln!("PA44 trace executable selection: {message}");
            } else { eprintln!("PA44 trace executable selection: conditional or pending"); }
            Waiting::Failed(crate::sema::census::fold_cause(
                &failure,
                "canonical trait selection work exhausted",
                "invalid canonical trait selection",
            ))
        }
    }
}

fn declaration_waiting(error: &str) -> Waiting {
    eprintln!("PA44 trace declaration selection: {error}");
    #[cfg(test)]
    selection::copy_trace::record(|| format!("declaration selection: {error}"));
    Waiting::Failed(crate::sema::census::fold_cause(
        &error,
        "canonical trait selection work exhausted",
        "invalid canonical trait selection",
    ))
}
