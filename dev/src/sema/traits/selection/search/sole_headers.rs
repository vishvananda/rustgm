//! A member of a subject that still holds inference variables is projected
//! through the one implementation header that can match the subject.
use super::{Declarations, Frame, Goal, Search, inference};
use crate::{
    resolve::model::DefId,
    sema::traits::{
        heads::Subject,
        implementations::{Candidates, Polarity},
        selection::{instantiation, refutation},
    },
    types::{
        ItemId, TypeId,
        infer::{self, TermId, probe::Probe},
        substitute::Bound,
    },
};

pub(super) enum Member {
    /// No single implementation header decides the member.
    Undecided,
    /// The selected implementation's member value met the equality's result.
    Inferred,
    /// The only implementation that can apply gives another member value.
    Absent,
}
struct Selected {
    owner: DefId,
    goal: Goal,
    template: TypeId,
}

impl Search<'_> {
    /// rustc projects `<E<?X> as It>::Item` through the only candidate that
    /// can match its subject, before that candidate's own conditions hold, so
    /// `<E<?X> as It>::Item == u8` binds `?X` through
    /// `impl<X> It for E<X> { type Item = X; }`. This is inference only:
    /// ordinary normalization still proves the equality once its subject is
    /// known, with the implementation's conditions.
    pub(super) fn infer_member_equality(
        &mut self,
        facts: &mut Declarations,
        frame: &mut Frame,
    ) -> Result<Member, String> {
        let Some(selected) = self.unique_member(facts, frame)? else {
            return Ok(Member::Undecided);
        };
        let first = frame.available_region().max(self.query.allocations.floor());
        let context = &mut frame.inputs.context;
        let instance = instantiation::instantiate(
            facts,
            context,
            selected.owner,
            first,
            selected.goal.constness(),
        )?;
        let end = first
            .checked_add(instance.allocated()?)
            .ok_or("member equality region identity space exhausted")?;
        self.query.allocations.record(end);
        self.query.reserve(frame.scope, first..end)?;
        // The probe matched this header on an identical copy of the inputs.
        context
            .equate_predicates(&facts.types, &selected.goal, &instance.goal)
            .map_err(inference)?;
        let mut fold = Bound::parameters_captured(&facts.types, &[], instance.regions.clone())?;
        let template = fold.apply(&mut facts.types, selected.template)?;
        context.account_work(fold.steps).map_err(inference)?;
        let value = context
            .instantiate(&mut facts.types, template, &instance.bindings)
            .map_err(inference)?;
        let result = frame
            .goal
            .projection_result()
            .ok_or("missing member equality result")?;
        match context.equate_scoped_terms(&facts.types, value, result) {
            Ok(()) => Ok(Member::Inferred),
            Err(infer::Error::Mismatch | infer::Error::Occurs) => Ok(Member::Absent),
            // A result that still projects is equated after normalization.
            Err(infer::Error::Normalization) => Ok(Member::Undecided),
            Err(error) => Err(inference(error)),
        }
    }

    /// The only implementation whose header can match a rigid subject, with
    /// no caller clause for the trait, and its own member definition. A
    /// numeric subject waits for its fallback, as a caller clause may apply.
    fn unique_member(
        &mut self,
        facts: &mut Declarations,
        frame: &mut Frame,
    ) -> Result<Option<Selected>, String> {
        let root = frame.goal.subject();
        if frame.equality_hint.is_some() || frame.language.is_some() {
            return Ok(None);
        }
        let first = frame.available_region().max(self.query.allocations.floor());
        let context = &mut frame.inputs.context;
        if decided(context.projection_item(&facts.types, root))?
            .flatten()
            .is_none()
            || decided(context.trait_result(&facts.types, root))?.unwrap_or(true)
        {
            return Ok(None);
        }
        let Some(application) = decided(context.projection_application(&facts.types, root))? else {
            return Ok(None);
        };
        if !application.arguments.is_empty()
            || facts.associated.callable_output() == Some(DefId(application.item.0))
        {
            return Ok(None);
        }
        let goal = application.predicate;
        let Some((item, _)) = goal.trait_arguments() else {
            return Ok(None);
        };
        let Some(Some(subject @ Subject::Rigid(_))) =
            decided(Subject::query(&facts.types, context, goal.subject()))?
        else {
            return Ok(None);
        };
        if self.caller.assumptions.may_have_subject(item, subject) {
            return Ok(None);
        }
        let Some(registry) = &mut facts.generics.implementations else {
            return Ok(None);
        };
        let Some(Candidates::Ready(owners)) = decided(registry.candidates(
            &mut facts.types,
            context,
            &goal,
            self.query.availability,
        ))?
        else {
            return Ok(None);
        };
        let owners = owners.as_slice().to_vec();
        let mut selected = None;
        for owner in owners {
            if refutation::implementation_negative(facts, owner)? {
                continue;
            }
            match header_matches(facts, context, root, owner, first)? {
                Some(false) => {}
                Some(true) if selected.is_none() => selected = Some(owner),
                Some(true) | None => return Ok(None),
            }
        }
        let Some(owner) = selected else {
            return Ok(None);
        };
        Ok(
            member_template(facts, owner, application.item)?.map(|template| Selected {
                owner,
                goal,
                template,
            }),
        )
    }
}

/// A query that needs a normal form first, such as one whose trait
/// subject is itself a projection, leaves the member undecided: ordinary
/// normalization proves the equality once that subject is known.
fn decided<T>(result: Result<T, infer::Error>) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(infer::Error::Normalization) => Ok(None),
        Err(error) => Err(inference(error)),
    }
}

/// Whether an implementation's header unifies with the projection's trait
/// application, tried on an isolated copy of its inputs. `None` when the
/// header cannot be decided before its inputs are known.
fn header_matches(
    facts: &mut Declarations,
    context: &mut infer::Context,
    root: TermId,
    owner: DefId,
    first: u32,
) -> Result<Option<bool>, String> {
    let registry = facts
        .generics
        .implementations
        .as_ref()
        .ok_or("missing member equality implementation registry")?;
    if registry
        .header(owner)
        .ok_or("missing validated member equality header")?
        .predicate
        .contains_projections(&facts.types)?
        || registry.polarity(&facts.types, &facts.associated, owner)? == Polarity::Reservation
    {
        return Ok(None);
    }
    let (mut probe, roots) = Probe::new(&facts.types, context, &[root]).map_err(inference)?;
    let trial = probe
        .context()
        .projection_application(&facts.types, roots[0])
        .map_err(inference)?;
    let instance = instantiation::instantiate(
        facts,
        probe.context(),
        owner,
        first,
        trial.predicate.constness(),
    )?;
    let matched =
        match probe
            .context()
            .equate_predicates(&facts.types, &trial.predicate, &instance.goal)
        {
            Ok(()) => Some(true),
            Err(infer::Error::Mismatch | infer::Error::Occurs) => Some(false),
            Err(infer::Error::Normalization) => None,
            Err(error) => return Err(inference(error)),
        };
    context
        .account_work(probe.context().steps)
        .map_err(inference)?;
    Ok(matched)
}

/// The implementation's own completed definition of a plain member. One it
/// inherits through specialization, or that projects or hides its value,
/// waits for ordinary normalization.
fn member_template(
    facts: &Declarations,
    owner: DefId,
    item: ItemId,
) -> Result<Option<TypeId>, String> {
    if facts
        .associated
        .type_definition(owner, DefId(item.0))
        .is_none()
    {
        return Ok(None);
    }
    let definition = crate::sema::projections::definition(facts, owner, item)?;
    if facts
        .generics
        .parameters
        .get(&definition)
        .is_some_and(|parameters| !parameters.is_empty())
    {
        return Ok(None);
    }
    let Some(template) = facts
        .definitions
        .get(definition.0 as usize)
        .copied()
        .flatten()
    else {
        return Ok(None);
    };
    Ok((facts.types.contains_projections(template) == Some(false)
        && facts.types.contains_opaques(template) == Some(false))
    .then_some(template))
}
