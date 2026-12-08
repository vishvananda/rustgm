//! Selected implementation templates share inputs while their premises remain pending.
use super::{Caller, Context, Declarations, inference, instantiation};
use crate::{
    resolve::model::DefId,
    sema::{
        projections::definition,
        traits::{heads::Subject, implementations::Availability},
    },
    types::{
        infer::{Error, TermId, arguments::Argument, probe::Probe},
        lifetime_proof::Obligations,
        outlives::ResultId,
        substitute::Bound,
    },
};

use std::ops::ControlFlow;

struct Application {
    result: ResultId,
    predicate: crate::types::infer::predicates::Predicate,
    arguments: Vec<Argument>,
}
fn application(
    facts: &mut Declarations,
    context: &mut Context,
    root: TermId,
) -> Result<Application, String> {
    if context
        .trait_result(&facts.types, root)
        .map_err(inference)?
    {
        let (id, predicate, arguments) =
            crate::sema::opaque::refinement::application(facts, context, root)?;
        return Ok(Application {
            result: ResultId::Opaque(id),
            predicate,
            arguments,
        });
    }
    let application = context
        .projection_application(&facts.types, root)
        .map_err(inference)?;
    Ok(Application {
        result: ResultId::Associated(application.item),
        predicate: application.predicate,
        arguments: application.arguments,
    })
}

struct Candidate {
    probe: Probe,
    instance: instantiation::Instance,
    arguments: Vec<Argument>,
    proof: Obligations,
}

/// Header compatibility must be unique before any associated result is inspected.
/// A compatible header which refines inputs still counts against uniqueness.
/// This returns structural equations only; the body retains the original query
/// until the ordinary selector proves every premise with fully determined inputs.
pub(in crate::sema) fn symbolic_result(
    facts: &mut Declarations,
    source: &mut Context,
    root: TermId,
    caller: &Caller<'_>,
) -> Result<Option<(TermId, Obligations)>, String> {
    let application = application(facts, source, root)?;
    if let ResultId::Associated(item) = application.result
        && facts.associated.callable_output() == Some(DefId(item.0))
        && application.arguments.is_empty()
    {
        return crate::sema::traits::callables::symbolic(
            facts,
            source,
            root,
            caller.first_region,
            false,
        );
    }
    let goal = &application.predicate;
    let (item, _) = goal
        .trait_arguments()
        .ok_or("missing projected trait goal")?;
    let subject = match Subject::query(&facts.types, source, goal.subject()) {
        Ok(Some(subject)) => subject,
        Ok(None) | Err(Error::Normalization) => return Ok(None),
        Err(error) => return Err(inference(error)),
    };
    if caller.assumptions.may_have_subject(item, subject) {
        return Ok(None);
    }
    let Some(registry) = &mut facts.generics.implementations else {
        return Ok(None);
    };
    let crate::sema::traits::implementations::Candidates::Ready(owners) = registry
        .candidates(&mut facts.types, source, goal, Availability::Validated)
        .map_err(inference)?
    else {
        return Ok(None);
    };
    let Some(owners) = positive(facts, source, root, caller, owners.as_slice())? else {
        return Ok(None);
    };
    if let ResultId::Associated(item) = application.result
        && let [owner] = owners.as_slice()
        && let Some(inputs) =
            super::header_inputs::independent(facts, source, goal, *owner).map_err(inference)?
    {
        let definition = definition(facts, *owner, item)?;
        let result = facts.infer_associated_definition(
            source,
            definition,
            &application.arguments,
            vec![(inputs.parameter, Argument::Type(inputs.value))],
            inputs.regions,
        )?;
        return Ok(Some((result, Obligations::new(caller.first_region))));
    }
    let mut compatible = Vec::new();
    let mut unconditional = false;
    for owner in owners {
        let ControlFlow::Continue(candidate) =
            Candidate::new(facts, source, root, owner, caller.first_region)?
        else {
            // An unfinished header can still match; it prevents uniqueness.
            return Ok(None);
        };
        let Some(candidate) = candidate else {
            continue;
        };
        // Winnowing discards only a candidate with a trait condition, so a
        // second unconditional header already prevents uniqueness. A large
        // family, such as every integer `Shl` impl for `?int`, stops here.
        if !candidate.conditional() {
            if unconditional {
                return Ok(None);
            }
            unconditional = true;
        }
        compatible.push(candidate);
    }
    let Some(mut selected) = winnow(facts, source, caller, compatible)? else {
        return Ok(None);
    };
    let before = selected.probe.context().steps;
    let result = selected.export(facts, source, caller, application.result);
    source
        .account_work(selected.probe.context().steps.saturating_sub(before))
        .map_err(inference)?;
    Ok(result?.map(|term| (term, selected.proof)))
}

/// The positive candidates. A negative implementation is never positive
/// evidence, so rustc never selects one for a projection: core's
/// `impl<T> !Iterator for [T]` leaves `<[?int] as Iterator>::Item` without an
/// implementation. A compatible negative header may refute the goal, which
/// only the ordinary selector decides, so it prevents a symbolic result.
fn positive(
    facts: &mut Declarations,
    source: &mut Context,
    root: TermId,
    caller: &Caller<'_>,
    owners: &[DefId],
) -> Result<Option<Vec<DefId>>, String> {
    let mut positive = Vec::with_capacity(owners.len());
    for &owner in owners {
        if !super::refutation::implementation_negative(facts, owner)? {
            positive.push(owner);
            continue;
        }
        if !matches!(
            Candidate::new(facts, source, root, owner, caller.first_region)?,
            ControlFlow::Continue(None)
        ) {
            return Ok(None);
        }
    }
    Ok(Some(positive))
}

/// The one compatible candidate, as rustc's winnowing leaves it. With more
/// than one, rustc evaluates each and discards those whose nested obligations
/// fail: `impl<I: Iterator> IntoIterator for I` matches every subject's header,
/// but not `&[?E; 0]`'s once `&[?E; 0]: Iterator` has no candidate. Here a
/// candidate is discarded only when one of its trait conditions is absent.
fn winnow(
    facts: &mut Declarations,
    source: &mut Context,
    caller: &Caller<'_>,
    compatible: Vec<Candidate>,
) -> Result<Option<Candidate>, String> {
    let mut remaining = None;
    let several = compatible.len() > 1;
    for mut candidate in compatible {
        if several && candidate.condition_absent(facts, source, caller)? {
            continue;
        }
        if remaining.is_some() {
            return Ok(None);
        }
        remaining = Some(candidate);
    }
    Ok(remaining)
}

impl Candidate {
    fn conditional(&self) -> bool {
        self.instance
            .goals
            .iter()
            .any(|goal| goal.trait_arguments().is_some())
    }

    /// Whether the ordinary selector finds no candidate for one of this
    /// header's trait conditions. A deferred, pending, proven or refuted
    /// condition keeps the candidate.
    fn condition_absent(
        &mut self,
        facts: &mut Declarations,
        source: &mut Context,
        caller: &Caller<'_>,
    ) -> Result<bool, String> {
        for goal in &self.instance.goals {
            if goal.trait_arguments().is_none() {
                continue;
            }
            let before = self.probe.context().steps;
            let selection = super::select_available_checked(
                facts,
                self.probe.context(),
                goal,
                Caller {
                    first_region: self.proof.regions.end,
                    retain_sized: false,
                    nesting: caller.nesting.nested(),
                    ..*caller
                },
                Availability::Validated,
            );
            source
                .account_work(self.probe.context().steps.saturating_sub(before))
                .map_err(inference)?;
            match selection {
                Ok(super::Selection::Absent) => return Ok(true),
                Ok(_) | Err(super::Failure::Pending(_) | super::Failure::Conditional(_)) => {}
                Err(super::Failure::Invalid(message)) => return Err(message),
            }
        }
        Ok(false)
    }

    fn new(
        facts: &mut Declarations,
        source: &mut Context,
        root: TermId,
        owner: DefId,
        first: u32,
    ) -> Result<ControlFlow<(), Option<Self>>, String> {
        let (mut probe, roots) = Probe::new(&facts.types, source, &[root]).map_err(inference)?;
        let mut fold = Bound::open_regions(first)?;
        let root = probe
            .context()
            .map_regions(&mut facts.types, roots[0], &mut fold)
            .map_err(inference)?;
        let mut proof = Obligations::new(first);
        proof.regions.end = fold
            .next_region()
            .ok_or("missing symbolic projection region interval")?;
        proof.equalities.extend(
            fold.opened_regions()
                .map(|(original, free)| (free, original)),
        );
        proof
            .equalities
            .sort_unstable_by_key(|&(free, original)| (free.0, original.0));
        let application = application(facts, probe.context(), root)?;
        let instance = instantiation::instantiate(
            facts,
            probe.context(),
            owner,
            proof.regions.end,
            application.predicate.constness(),
        )?;
        proof.regions.end += instance.allocated()?;
        let compatible =
            probe
                .context()
                .equate_predicates(&facts.types, &application.predicate, &instance.goal);
        source
            .account_work(probe.context().steps)
            .map_err(inference)?;
        match compatible {
            Ok(()) => Ok(ControlFlow::Continue(Some(Self {
                probe,
                instance,
                arguments: application.arguments,
                proof,
            }))),
            Err(Error::Mismatch | Error::Occurs) => Ok(ControlFlow::Continue(None)),
            Err(Error::Normalization | Error::Unresolved) => Ok(ControlFlow::Break(())),
            Err(error) => Err(inference(error)),
        }
    }

    /// A header variable that only a callable premise's output determines
    /// takes that callable's actual output, as rustc's projection of the
    /// premise does once the implementation is selected. With
    /// `impl<B, F: FnMut(u8) -> Option<B>> Source for Gen<F> { type Item = B; }`
    /// and a closure returning `Option<?X>`, `Item` is the closure's own `?X`;
    /// `?X` may itself await `Item`'s use. The callable premise stays with the
    /// ordinary selector. A result that already names only source holes is left
    /// alone. Returns false when the output cannot have the premise's shape.
    fn determine_callable_results(&mut self, facts: &mut Declarations) -> Result<bool, String> {
        let Some(output) = facts.associated.callable_output() else {
            return Ok(true);
        };
        let scoped = self.instance.quantified.is_some();
        for index in 0..self.instance.goals.len() {
            if scoped
                && !self
                    .instance
                    .quantified
                    .as_ref()
                    .is_some_and(|q| q.determines(index))
            {
                continue;
            }
            let goal = &self.instance.goals[index];
            let (subject, Some(result)) = (goal.subject(), goal.projection_result()) else {
                continue;
            };
            let item = self
                .probe
                .context()
                .projection_item(&facts.types, subject)
                .map_err(inference)?;
            if item.map(|item| DefId(item.0)) != Some(output)
                || self
                    .probe
                    .names_inputs(&facts.types, result)
                    .map_err(inference)?
            {
                continue;
            }
            let first = self.proof.regions.end;
            let Some((actual, proof)) = crate::sema::traits::callables::symbolic(
                facts,
                self.probe.context(),
                subject,
                first,
                true,
            )?
            else {
                continue;
            };
            if scoped {
                // A determining instance of a universal premise is allowed to
                // expose only a result independent of its scoped lifetimes.
                // Do not move the opened callable's input evidence out of it.
                if !self.region_independent(facts, [result, actual])? {
                    continue;
                }
            } else {
                self.proof.extend(proof)?;
            }
            match self.probe.context().equate(&facts.types, result, actual) {
                Ok(()) => {}
                Err(Error::Mismatch | Error::Occurs) => return Ok(false),
                Err(error) => return Err(inference(error)),
            }
        }
        Ok(true)
    }

    fn region_independent(
        &mut self,
        facts: &mut Declarations,
        terms: [TermId; 2],
    ) -> Result<bool, String> {
        let mut observer = Bound::observe_regions();
        let map = self
            .probe
            .context()
            .map_region_roots(&mut facts.types, &terms, &mut observer);
        match map {
            Ok(_) => {}
            Err(Error::Normalization | Error::Unresolved) => return Ok(false),
            Err(error) => return Err(inference(error)),
        }
        self.probe
            .context()
            .account_work(observer.steps)
            .map_err(inference)?;
        Ok(observer.observed_regions().next().is_none())
    }

    /// A header variable that only a projection premise's result determines
    /// takes that projection's own symbolic result, as rustc's projection of
    /// the premise does once the implementation is selected. With
    /// `impl<'a, T: 'a + Copy, I: Iter<Item = &'a T>> Iter for Copied<I>`
    /// and `I = Slice<'_, ?int>`, `Item` is the slice's own `?int` through
    /// `Slice`'s header, before anything fixes the integer. A premise whose
    /// result projects again is followed until it names a type. The premise
    /// stays with the ordinary selector. Returns false when the premise's
    /// result cannot have that shape.
    fn determine_projected_results(
        &mut self,
        facts: &mut Declarations,
        caller: &Caller<'_>,
    ) -> Result<bool, String> {
        let callable = facts.associated.callable_output();
        for index in 0..self.instance.goals.len() {
            let goal = &self.instance.goals[index];
            let (subject, Some(result)) = (goal.subject(), goal.projection_result()) else {
                continue;
            };
            if self
                .probe
                .names_inputs(&facts.types, result)
                .map_err(inference)?
            {
                continue;
            }
            let mut projection = subject;
            let mut nesting = caller.nesting;
            let actual = loop {
                let item = self
                    .probe
                    .context()
                    .projection_item(&facts.types, projection)
                    .map_err(inference)?;
                let Some(item) = item else {
                    break Some(projection);
                };
                if callable == Some(DefId(item.0)) {
                    break None;
                }
                // Past the proof depth limit the premise stays undetermined,
                // as it was before this inference, for the ordinary selector.
                let Ok(level) = nesting.nested().checked() else {
                    break None;
                };
                nesting = level;
                let nested = Caller {
                    first_region: self.proof.regions.end,
                    nesting,
                    ..*caller
                };
                let Some((next, proof)) =
                    symbolic_result(facts, self.probe.context(), projection, &nested)?
                else {
                    break None;
                };
                self.proof.extend(proof)?;
                projection = next;
            };
            let Some(actual) = actual else {
                continue;
            };
            match self.probe.context().equate(&facts.types, result, actual) {
                // A result that still projects waits for normalization.
                Ok(()) | Err(Error::Normalization) => {}
                Err(Error::Mismatch | Error::Occurs) => return Ok(false),
                Err(error) => return Err(inference(error)),
            }
        }
        Ok(true)
    }

    fn export(
        &mut self,
        facts: &mut Declarations,
        source: &mut Context,
        caller: &Caller<'_>,
        item: ResultId,
    ) -> Result<Option<TermId>, String> {
        if !self.probe.preserves_inputs(source).map_err(inference)? {
            return Ok(None);
        }
        if matches!(item, ResultId::Associated(_)) {
            let ordinary = self.instance.quantified.is_none();
            if ordinary {
                // A bare fresh output may alias its actual determining clause.
                // With a scoped premise, inspect only its separately marked
                // determining instance, never install a direct projection alias.
                self.probe
                    .context()
                    .account_work(self.instance.goals.len())
                    .map_err(inference)?;
                let aliases = self.instance.goals.iter().filter_map(|goal| {
                    goal.projection_result()
                        .map(|result| (goal.subject(), result))
                });
                self.probe
                    .alias_fresh_results(&facts.types, aliases)
                    .map_err(inference)?;
            }
            if !self.determine_callable_results(facts)?
                || (ordinary && !self.determine_projected_results(facts, caller)?)
            {
                return Ok(None);
            }
        }
        let result = match item {
            ResultId::Associated(item) => {
                let definition = definition(facts, self.instance.owner, item)?;
                facts.infer_associated_definition(
                    self.probe.context(),
                    definition,
                    &self.arguments,
                    std::mem::take(&mut self.instance.bindings),
                    std::mem::take(&mut self.instance.regions),
                )?
            }
            ResultId::Opaque(id) => {
                let Some(result) = crate::sema::opaque::refinement::result(
                    facts,
                    self.probe.context(),
                    crate::sema::opaque::refinement::Inputs {
                        owner: self.instance.owner,
                        id,
                        arguments: std::mem::take(&mut self.arguments),
                        bindings: std::mem::take(&mut self.instance.bindings),
                        regions: std::mem::take(&mut self.instance.regions),
                    },
                )?
                else {
                    return Ok(None);
                };
                result
            }
        };
        self.proof
            .equalities
            .append(&mut self.probe.context().region_equalities);
        let mut restoration = self.proof.restoration()?;
        let result = self
            .probe
            .context()
            .map_regions(&mut facts.types, result, &mut restoration)
            .map_err(inference)?;
        self.probe
            .export(&facts.types, source, result)
            .map_err(inference)
    }
}
