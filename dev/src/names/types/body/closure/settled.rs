//! A parked closure resumes after its creator settled a shared output or capture hole.
//!
//! The creator writes an output hole in the public frame of the closure
//! signature, one binder inside the creator's universals. A captured local
//! already belongs to the creator's frame. Inference regions are free in
//! both. The resumed body reads the hole in the body's frame,
//! where those universals are the leading lexical slots and imported regions
//! have their own slots. The hole is translated before the body finishes, and
//! each creator region without a slot gets a new universal of the closure.
//!
//! The body proves its requirements between those universals only with the
//! creator's help, as rustc propagates a closure's region requirements: the
//! closure assumes each edge between a settled region and another of its
//! universals, and the creator proves the edge between the corresponding
//! regions of its own frame.
use super::signature::{CapturedRegions, Scope};
use super::{
    Body, BodyScratch, ClosureId, HashMap, Predicate, Region, RegionFact, Result, Shape, Site,
    State, Term, TypeId, TypedCrate, is_shared_input, terms,
};
use crate::names::types::regions::capture::OutputSources;
use crate::names::types::regions::substitute::SignatureOrder;

/// The creator of a parked closure with open holes.
pub(super) struct Creator {
    body: Site,
    /// A shared result hole is filled outside the public function binder.
    caller_result: bool,
    /// The creator region of each universal slot of the closure, if any.
    origins: Box<[Option<Region>]>,
    captured: Option<super::environment::CaptureInputs>,
}

impl Body<'_, '_> {
    /// Remember the creator of a closure parked with open holes.
    pub(super) fn record_creator(
        &mut self,
        (id, public): (ClosureId, Term),
        state: &mut State,
        scope: &Scope,
        regions: &CapturedRegions,
    ) -> Result<()> {
        let captured = self.deferred_input_capture(id, state)?;
        let State::Deferred(deferred) = state else {
            return Ok(());
        };
        if deferred.open_components.is_empty() {
            return Ok(());
        }
        let origins = (0..deferred.universal_slots)
            .map(|index| {
                let slot = Region::Bound { depth: 0, index };
                let origin = scope.capture_origin(slot, 0, regions);
                (index < scope.lexical() || origin != slot).then_some(origin)
            })
            .collect();
        deferred.creator = Some(Box::new(Creator {
            body: self.regions.root,
            caller_result: self.scratch.terms.has_caller_result(public),
            origins,
            captured,
        }));
        Ok(())
    }
}

/// Holes translated into a resumed body's frame.
pub(super) struct Settled {
    holes: Vec<terms::SettledHole>,
    types: HashMap<Term, TypeId>,
    /// Each closure universal that names a creator region in a settled hole.
    slots: Vec<(u32, Region)>,
    binders: u32,
    added: u32,
}

impl Settled {
    pub(super) fn translated(&self, component: Term) -> Option<TypeId> {
        self.types.get(&component).copied()
    }

    pub(super) fn names(&self, region: Region) -> bool {
        matches!(region, Region::Bound { depth: 0, index }
            if self.slots.iter().any(|&(slot, _)| slot == index))
    }

    pub(super) fn restore(self, body: &mut Body<'_, '_>) {
        for hole in self.holes {
            body.scratch.terms.restore_hole(hole);
        }
    }
}

/// A creator proves the forwarded edges in its own region proof. A defining
/// body of an opaque type and an initializer are proved before their
/// children resume, so their closures keep the hole unresolved.
pub(super) fn can_forward(typed: &TypedCrate, creator: &Creator, scratch: &BodyScratch) -> bool {
    let nested = scratch
        .pending_closures
        .iter()
        .any(|child| matches!(child.state, State::Deferred(_)));
    let proved = typed
        .initializers
        .iter()
        .any(|init| init.value == creator.body)
        || typed.captured_cfgs.as_deref().is_some_and(|cfgs| {
            typed
                .functions
                .iter()
                .any(|function| function.body == creator.body && cfgs.contains_key(&function.def))
        });
    !nested && !proved
}

impl Body<'_, '_> {
    /// Translate each settled hole into the body's frame. Returns `None`,
    /// leaving every hole as the creator wrote it, when a region has no
    /// meaning in the body, such as a binder of the closure itself.
    pub(super) fn translate_settled_holes(
        &mut self,
        components: &[Term],
        creator: &Creator,
        (lexical, binders): (u32, u32),
    ) -> Result<Option<Settled>> {
        let mut pending: HashMap<Region, u32> = HashMap::default();
        let mut slots = Vec::new();
        let mut added = 0;
        let mut found = Vec::new();
        for &component in components {
            let Some(ty) = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, component)
                .map_err(|failure| self.checker.error(self.regions.root, failure.message()))?
            else {
                continue;
            };
            let walk = &mut self.scratch.region_types;
            let free = walk.summary(&self.checker.typed, ty).free.clone();
            if walk.exhausted {
                return Ok(None);
            }
            let mut foreign = false;
            for region in free {
                let slot = match region {
                    Region::Static | Region::Erased => continue,
                    Region::Pending(id) if is_shared_input(id) => continue,
                    Region::Bound { depth, index }
                        if depth == u32::from(creator.captured.is_none()) && index < lexical =>
                    {
                        index
                    }
                    Region::Bound { depth: 0, index }
                        if creator.caller_result && index < lexical =>
                    {
                        index
                    }
                    Region::Bound { depth: 0, .. } if creator.captured.is_none() => {
                        return Ok(None);
                    }
                    Region::Pending(_) | Region::Bound { depth: 0, .. } => {
                        *pending.entry(region).or_insert_with(|| {
                            creator
                                .origins
                                .iter()
                                .position(|&origin| origin == Some(region))
                                .map_or_else(
                                    || {
                                        added += 1;
                                        binders + added - 1
                                    },
                                    crate::arena_index::offset,
                                )
                        })
                    }
                    Region::Bound { .. } => return Ok(None),
                };
                let origin = match region {
                    Region::Bound { index, .. } => Region::Bound { depth: 0, index },
                    _ => region,
                };
                if !slots.contains(&(slot, origin)) {
                    slots.push((slot, origin));
                }
                foreign = true;
            }
            if foreign {
                found.push((component, ty));
            }
        }
        if found.is_empty() {
            return Ok(None);
        }
        let mut settled = Settled {
            holes: Vec::new(),
            types: HashMap::default(),
            slots,
            binders,
            added,
        };
        let translate = |region, nesting| match region {
            Region::Bound { depth, index }
                if creator.captured.is_none() && depth == nesting + 1 =>
            {
                Region::Bound {
                    depth: nesting,
                    index,
                }
            }
            Region::Bound { depth, index } if creator.captured.is_some() && depth == nesting => {
                pending
                    .get(&Region::Bound { depth: 0, index })
                    .map_or(region, |&index| Region::Bound { depth, index })
            }
            Region::Pending(_) => pending.get(&region).map_or(region, |&index| Region::Bound {
                depth: nesting,
                index,
            }),
            _ => region,
        };
        if let Some(capture) = &creator.captured {
            self.import_capture_proofs(capture, &translate)?;
        }
        self.scratch.substitutions.reset();
        for (component, ty) in found {
            let translated = self.scratch.substitutions.rewrite(
                &mut self.checker.typed.types,
                ty,
                0,
                &translate,
            );
            settled.types.insert(component, translated);
            settled
                .holes
                .extend(self.scratch.terms.translate_hole(component, translated));
        }
        self.universal_slots += added;
        Ok(Some(settled))
    }

    /// Give the finished signature a binder for each creator region that
    /// had no slot of its own.
    pub(super) fn extend_settled_binders(
        &mut self,
        signature: TypeId,
        settled: &Settled,
    ) -> TypeId {
        let types = &mut self.checker.typed.types;
        if settled.added == 0 || !matches!(types.get(signature), Shape::Function { .. }) {
            return signature;
        }
        let shape = types.get(signature);
        self.scratch.substitutions.map_signature(
            types,
            shape,
            settled.binders + settled.added,
            &|region, _| region,
            SignatureOrder::Inputs,
        )
    }

    /// Send each edge between a settled region and another universal of the
    /// closure to the creator, in either direction. The closure assumes the
    /// edge, and the creator proves it between its own regions.
    pub(super) fn forward_settled_requirements(
        &mut self,
        (id, source): (ClosureId, Site),
        settled: &Settled,
        creator: &Creator,
        (regions, uses): (usize, usize),
    ) -> Result<()> {
        let root = self.regions.root;
        let typed = &self.checker.typed;
        let binders = settled.binders + settled.added;
        let mut flow = OutputSources::new(
            typed,
            (root, binders),
            &typed.regions[regions..],
            &typed.contracts.uses[uses..],
            false,
        );
        flow.index();
        let origin = |slot: u32| {
            settled
                .slots
                .iter()
                .find(|&&(settled, _)| settled == slot)
                .map(|&(_, origin)| origin)
                .or_else(|| creator.origins.get(slot as usize).copied().flatten())
        };
        let mut edges = Vec::new();
        for slot in 0..binders {
            let Some(shorter) = origin(slot) else {
                continue;
            };
            let target = Region::Bound {
                depth: 0,
                index: slot,
            };
            let target_settled = settled.names(target);
            // Stop at the first universal on each path. Its own edges are
            // visited from that universal.
            let complete = flow.visit_while(target, |region| match region {
                Region::Bound { depth: 0, index } if region != target => {
                    if let Some(longer) = origin(index)
                        && (target_settled || settled.names(region))
                        && longer != shorter
                        && !edges.contains(&(index, slot, longer, shorter))
                    {
                        edges.push((index, slot, longer, shorter));
                    }
                    false
                }
                Region::Static => false,
                _ => true,
            });
            if !complete {
                return Err(self
                    .checker
                    .error(root, "closure result region work budget exhausted"));
            }
        }
        let typed = &mut self.checker.typed;
        for (from, to, longer, shorter) in edges {
            typed.regions.push(RegionFact::ClosureRequirement {
                body: root,
                enclosing: creator.body,
                regions: [
                    RegionFact::pack_region(longer),
                    RegionFact::pack_region(shorter),
                ],
            });
            let bound = |index| Region::Bound { depth: 0, index };
            typed
                .contracts
                .signatures
                .entry(id.symbol())
                .or_default()
                .predicates
                .push((source, Predicate::Region(bound(from), bound(to))));
        }
        Ok(())
    }
}
