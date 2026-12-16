use super::{
    Application, Argument, Assumptions, Checker, DefId, HashMap, List, Predicate, ProjectionInputs,
    ProjectionSubstitution, Region, RegionFact, RegionUnit, Result, Site, Term, Terms, TraitProof,
    TypeId, TypedCrate,
};
use crate::names::types::FactResult;
use crate::names::types::regions::scoped_proofs::Position;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Comparison {
    #[default]
    None,
    Closed,
    Captured,
}

#[derive(Default)]
pub(super) struct Premises {
    selected: HashMap<(DefId, Application), bool>,
    owner: Option<DefId>,
    assumptions: Assumptions,
    solver: TraitProof,
    terms: Terms,
    lifetimes: Vec<Region>,
}

impl Checker<'_> {
    pub(super) fn signature_comparison_owner(
        &self,
        source: Site,
        context: ProjectionSubstitution<'_>,
        (opened, inputs): (bool, ProjectionInputs),
    ) -> Option<(DefId, List)> {
        if !self.inspect_generics
            || opened
            || inputs != ProjectionInputs::Infer
            || self.typed.contracts.quantifiers.get().is_none()
        {
            return None;
        }
        let captures = match context {
            ProjectionSubstitution::CapturedSignature(captures, _) => captures,
            ProjectionSubstitution::Callable(_) | ProjectionSubstitution::Ordinary => List::EMPTY,
            _ => return None,
        };
        let &owner = self.references.get(&source)?;
        (self.has_projected_signature(owner)
            && self
                .owner_predicates(owner)
                .iter()
                .any(|&(_, predicate)| matches!(predicate, Predicate::ForAll(_))))
        .then_some((owner, captures))
    }

    pub(super) fn signature_premise(
        &mut self,
        source: Site,
        (owner, captures): (DefId, List),
        projection: TypeId,
        subject: Term,
    ) -> Result<Comparison> {
        let types = &self.typed.types;
        let Some(subject) = subject
            .concrete()
            .filter(|&subject| !types.has_parameters(subject))
        else {
            return Ok(Comparison::None);
        };
        let (_, application) = self.projection_goal(projection);
        let closed = application.has_closed_regions(types);
        let applied_slots = types.region_lists.get(application.lifetimes);
        let captured_regions = captures != List::EMPTY
            && (!closed
                || applied_slots.contains(&Region::Static)
                    && types.region_lists.get(captures).contains(&Region::Static));
        let comparison = if !captured_regions && closed && !types.has_regions(subject) {
            Comparison::Closed
        } else if captured_regions
            && !types.has_regions(application.subject)
            && !types
                .arguments
                .get(application.arguments)
                .iter()
                .any(|arg| matches!(arg, Argument::Type(ty) if ty.may_have_regions(types)))
        {
            Comparison::Captured
        } else {
            return Ok(Comparison::None);
        };
        let results = self.typed.traits.results_mut()?;
        let mut work = results
            .projections
            .ranked_signatures
            .take()
            .unwrap_or_default();
        let key = match comparison {
            Comparison::Captured if !closed => {
                work.written_application(&mut self.typed, owner, captures, application)
            }
            _ => Some(application),
        };
        let result = if let Some(application) = key {
            work.select(self, source, owner, application)
                .map(|selected| {
                    if selected {
                        comparison
                    } else {
                        Comparison::None
                    }
                })
        } else {
            Ok(Comparison::None)
        };
        self.typed
            .traits
            .results_mut()?
            .projections
            .ranked_signatures = Some(work);
        result
    }
}

impl Premises {
    fn written_application(
        &mut self,
        typed: &mut TypedCrate,
        owner: DefId,
        captures: List,
        mut application: Application,
    ) -> Option<Application> {
        let early = &typed.contracts.signatures.get(&owner)?.early;
        let captured_regions = typed.types.region_lists.get(captures);
        self.lifetimes.clear();
        let mut opened = false;
        for &region in typed.types.region_lists.get(application.lifetimes) {
            let formal = if region == Region::Static {
                region
            } else {
                let position = captured_regions
                    .iter()
                    .position(|&actual| actual == region)?;
                opened = true;
                Region::Bound {
                    depth: 0,
                    index: early.get(position)?.index,
                }
            };
            self.lifetimes.push(formal);
        }
        if !opened {
            return None;
        }
        application.lifetimes = typed.types.region_lists.intern(&self.lifetimes);
        Some(application)
    }

    fn select(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        owner: DefId,
        application: Application,
    ) -> Result<bool> {
        let key = (owner, application);
        if let Some(&selected) = self.selected.get(&key) {
            return Ok(selected);
        }
        if self.owner != Some(owner) {
            self.assumptions.clear();
            self.assumptions.extend(checker, owner, source)?;
            self.owner = Some(owner);
        }
        let selected = self
            .solver
            .select_annotation_premise(
                checker,
                source,
                &mut self.terms,
                &self.assumptions,
                application,
            )?
            .is_some();
        if self.selected.len() < 65_536 {
            self.selected.insert(key, selected);
        }
        Ok(selected)
    }
}

pub(super) fn retain_comparison(
    typed: &mut TypedCrate,
    unit: &RegionUnit,
    site: Site,
    start: Position,
    written: List,
    opened: List,
) -> FactResult<()> {
    let regions = &typed.types.region_lists;
    typed.regions.extend(
        regions
            .get(written)
            .iter()
            .copied()
            .zip(regions.get(opened).iter().copied())
            .filter(|&(actual, witness)| actual != witness)
            .map(|(actual, witness)| RegionFact::equality(unit.root, site, actual, witness)),
    );
    retain_scope(typed, unit, site, start)?;

    Ok(())
}

pub(super) fn retain_scope(
    typed: &mut TypedCrate,
    unit: &RegionUnit,
    site: Site,
    start: Position,
) -> FactResult<()> {
    let proof = typed.contracts.dispatch_proofs.len();
    typed.retain_dispatch_proof(unit.root, site, start, unit.next.get())?;
    typed
        .contracts
        .scoped_proofs
        .get_or_insert_with(Box::default)
        .push_explicit_binder(proof, 0)?;

    Ok(())
}
