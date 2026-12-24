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
    Body, Checker, ClosureId, HashMap, Predicate, Region, RegionFact, Result, Shape, Site, State,
    Term, TypeId, TypedCrate, is_shared_input, terms,
};
use crate::names::types::regions::capture::OutputSources;
use crate::names::types::regions::substitute::SignatureOrder;

/// The creator of a parked closure with open holes.
pub(super) struct Creator {
    body: Site,
    /// The creator fills these holes outside the public function binder.
    caller_component: bool,
    /// The creator region of each universal slot of the closure, if any.
    origins: Box<[Option<Region>]>,
    captured: Option<super::environment::CaptureInputs>,
}

impl Body<'_, '_> {
    // A call can now supply an argument captured by a nested closure.
    // The first call can also fix the Self type of an associated result written
    // into a captured container. Name that result in the creator's frame,
    // leaving the child to prove the store into the translated storage.
    pub(in crate::names::types::body) fn advance_call_captures(
        &mut self,
        site: Site,
        id: ClosureId,
    ) -> Result<()> {
        let Some(&index) = self
            .scratch
            .pending_environments
            .as_deref()
            .and_then(|pending| pending.calls.as_deref())
            .and_then(|calls| calls.get(&id))
        else {
            return Ok(());
        };
        self.advance_deferred_child(index, false)?;
        let State::Deferred(child) = &self.scratch.pending_closures[index].state else {
            return Ok(());
        };
        let Some(capture) = child.creator.as_deref().and_then(|c| c.captured.as_ref()) else {
            return Ok(());
        };
        let Some(work) = child
            .scratch
            .full()
            .and_then(|s| s.local_projections.pending.as_deref())
        else {
            return Ok(());
        };
        let mut results = Vec::new();
        let terms = &mut self.scratch.terms;
        for &component in &child.open_components[capture.signature..] {
            let Some((member, goal)) = work.captured_projection(terms, component) else {
                continue;
            };
            let Some(application) = goal
                .resolve(&mut self.checker.typed.types, terms)
                .map_err(|failure| self.checker.error(site, failure.message()))?
            else {
                continue;
            };
            let types = &self.checker.typed.types;
            if types.has_regions(application.subject)
                || types.has_parameters(application.subject)
                || types.contains_projection(application.subject)
            {
                continue;
            }
            results.push((component, member, application));
        }
        for (component, member, application) in results {
            let mut lifetimes = self
                .checker
                .typed
                .types
                .region_lists
                .get(application.lifetimes)
                .to_vec();
            // Numeric inference ids belong to the child. Only equality
            // among repeated lifetime arguments transfers to the creator.
            let mut replacements = HashMap::default();
            for region in &mut lifetimes {
                if !matches!(region, Region::Static | Region::Erased) {
                    *region = *replacements
                        .entry(*region)
                        .or_insert_with(|| self.region_var(site, super::RegionOrigin::Inference));
                }
            }
            let types = &mut self.checker.typed.types;
            let lifetimes = types.region_lists.intern(&lifetimes);
            let projection = types.intern(Shape::Projection(
                member,
                application.subject,
                lifetimes,
                application.arguments,
            ));
            let result = self.normalize_required_type(site, projection)?;
            self.unify(component, result.into(), site)?;
        }
        Ok(())
    }

    // A callback can return a pair of readers through an adapter.
    // Once the caller has supplied I, use its own frame to normalize
    // I::Tail. Both the subject and the result must cross the binder.
    // Leave projections involving a local input to the resumed body.
    pub(in crate::names::types::body) fn advance_returned_projections(&mut self) -> Result<()> {
        let mut ready = Vec::new();
        for pending in &self.scratch.pending_closures {
            let State::Deferred(child) = &pending.state else {
                continue;
            };
            if child.open_components.is_empty() {
                continue;
            }
            let Some(work) = child
                .scratch
                .full()
                .and_then(|scratch| scratch.local_projections.pending.as_deref())
            else {
                continue;
            };
            let terms = &mut self.scratch.terms;
            for &component in &child.open_components {
                if terms.find_root(component) != component {
                    continue;
                }
                let Some((member, goal)) = work.captured_projection(terms, component) else {
                    continue;
                };
                if goal.lifetimes != super::List::EMPTY
                    || !child
                        .open_components
                        .iter()
                        .any(|&term| terms.find_root(term) == terms.find_root(goal.subject))
                {
                    continue;
                }
                let Some(application) = goal
                    .resolve(&mut self.checker.typed.types, terms)
                    .map_err(|failure| self.checker.error(pending.source, failure.message()))?
                else {
                    continue;
                };
                let projection = self.checker.typed.types.intern(Shape::Projection(
                    member,
                    application.subject,
                    application.lifetimes,
                    application.arguments,
                ));
                ready.push((pending.source, component, projection));
            }
        }
        for (source, component, projection) in ready {
            let result = self.normalize_required_type(source, projection)?;
            self.unify(component, result.into(), source)?;
        }
        Ok(())
    }

    fn sole_borrowed_parameter(&mut self, signature: Term) -> Option<(Term, Term)> {
        let (
            signature,
            Some(Shape::Function {
                binders: 1..,
                parameters,
                ..
            }),
        ) = self.shape(signature)
        else {
            return None;
        };
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        if terms.list_len(types, signature, parameters) != 1 {
            return None;
        }
        let input = terms.find_root(terms.list_child(types, signature, parameters, 0));
        let Some(Shape::Reference(_, Region::Bound { depth: 0, .. }, referent)) =
            terms.shape(types, input)
        else {
            return None;
        };
        Some((input, referent))
    }

    // In FnOnce(&mut T), a write such as *slot = None can establish
    // T = Option<_> before a later call supplies the element lifetime.
    // Translate the entire shared T when resuming. The caller may already
    // have resolved the nominal and its fields into one canonical type.
    fn retain_borrowed_hole(&mut self, public: Term, state: &mut State, holes: &[Term]) -> bool {
        let State::Deferred(deferred) = state else {
            return false;
        };
        if deferred.open_components.is_empty() {
            return false;
        }
        let Some((_, referent)) = self.sole_borrowed_parameter(deferred.signature) else {
            return false;
        };
        let Some((input, _)) = self.sole_borrowed_parameter(public) else {
            return false;
        };
        // The whole referent crosses this binder only if it has no
        // regions of its own yet and the caller can still supply it.
        let terms = &self.scratch.terms;
        let root = terms.find_root(referent);
        // In a parser such as |input: &mut _| read(input), the later
        // call supplies the referent without a contextual input hint.
        // Its lifetimes belong outside the borrow of the input.
        let open = deferred.open_components.contains(&root);
        if root.concrete().is_some()
            || !open && !holes.iter().any(|&ty| terms.find_root(ty) == root)
            || !self.signature_regions(referent, |_| true).is_empty()
        {
            return false;
        }
        self.scratch.terms.retain_caller_child(input);
        // A bare projected result can be another open component of the
        // same call. Its binding also comes from outside the signature.
        if let Some(Shape::Function { result, .. }) = self.shape(public).1
            && deferred
                .open_components
                .contains(&self.scratch.terms.find_root(result))
        {
            self.scratch.terms.retain_caller_child(public);
        }
        if !open {
            deferred.open_components.clear();
            deferred.open_components.push(referent);
        }
        true
    }

    /// Remember the creator of a closure parked with open holes.
    pub(super) fn record_creator(
        &mut self,
        (id, public): (ClosureId, Term),
        state: &mut State,
        (scope, regions): (&Scope, &CapturedRegions),
        holes: &[Term],
    ) -> Result<()> {
        let borrowed = self.retain_borrowed_hole(public, state, holes);
        let captured = self.deferred_input_capture(id, state)?;
        let State::Deferred(deferred) = state else {
            return Ok(());
        };
        if deferred
            .scratch
            .full()
            .is_some_and(Self::has_pending_formations)
        {
            let index = self.scratch.pending_closures.len();
            self.scratch
                .pending_environments
                .get_or_insert_with(Box::default)
                .calls
                .get_or_insert_with(Box::default)
                .insert(id, index);
        }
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
            caller_component: borrowed || self.scratch.terms.has_caller_component(public),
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
    pending: HashMap<Region, u32>,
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
        self.restore_terms(&mut body.scratch.terms);
    }

    pub(super) fn restore_terms(self, terms: &mut terms::Terms) {
        for hole in self.holes {
            terms.restore_hole(hole);
        }
    }

    pub(super) fn translated_holes(&self) -> impl Iterator<Item = Term> + '_ {
        self.types.keys().copied()
    }
}

/// A creator proves the forwarded edges in its own region proof. A defining
/// body of an opaque type and an initializer are proved before their
/// children resume, so their closures keep the hole unresolved.
pub(super) fn can_forward(typed: &TypedCrate, creator: &Creator) -> bool {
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
    !proved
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
        inherited_holes: &[Term],
    ) -> Result<Option<Settled>> {
        let mut pending: HashMap<Region, u32> = HashMap::default();
        let mut slots = Vec::new();
        let mut added = 0;
        let mut found = Vec::new();
        for (position, &component) in components.iter().enumerate() {
            let captured = creator
                .captured
                .as_ref()
                .is_some_and(|c| position >= c.signature);
            let inherited = !captured
                && inherited_holes.iter().any(|&hole| {
                    self.scratch.terms.find_root(hole) == self.scratch.terms.find_root(component)
                });
            let caller_frame = captured || creator.caller_component || inherited;
            let Some(ty) = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, component)
                .map_err(|failure| self.checker.error(self.regions.root, failure.message()))?
            else {
                continue;
            };
            let walk = &mut self.scratch.region_types;
            // A function item has no borrowed storage, but its callable
            // signature can contain lifetimes inferred by the creator.
            let visible = match self.checker.typed.types.get(ty) {
                Shape::Item(_, signature, ..) => signature,
                _ => ty,
            };
            let free = walk.summary(&self.checker.typed, visible).free.clone();
            if walk.exhausted {
                return Ok(None);
            }
            let mut foreign = false;
            for region in free {
                let slot = match region {
                    Region::Static | Region::Erased => continue,
                    Region::Pending(id) if is_shared_input(id) => continue,
                    Region::Bound { depth, index }
                        if depth == u32::from(!captured) && index < lexical =>
                    {
                        index
                    }
                    Region::Bound { depth: 0, index } if caller_frame && index < lexical => index,
                    Region::Bound { depth: 0, .. } if !caller_frame => {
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
                found.push((component, ty, captured, caller_frame));
            }
        }
        if found.is_empty() {
            return Ok(None);
        }
        let mut settled = Settled {
            holes: Vec::new(),
            types: HashMap::default(),
            slots,
            pending: HashMap::default(),
            binders,
            added,
        };
        let translate = |region, nesting, captured: bool, caller_frame: bool| match region {
            Region::Bound { depth, index } if !captured && depth == nesting + 1 => Region::Bound {
                depth: nesting,
                index,
            },
            Region::Bound { depth, index } if caller_frame && depth == nesting => pending
                .get(&Region::Bound { depth: 0, index })
                .map_or(region, |&index| Region::Bound { depth, index }),
            Region::Pending(_) => pending.get(&region).map_or(region, |&index| Region::Bound {
                depth: nesting,
                index,
            }),
            _ => region,
        };
        if let Some(capture) = &creator.captured {
            self.import_capture_proofs(capture, &|r, n| translate(r, n, true, true))?;
        }
        let mut mode = None;
        for (component, ty, captured, caller_frame) in found {
            if mode != Some((captured, caller_frame)) {
                // A type may occur under both binders.
                self.scratch.substitutions.reset();
                mode = Some((captured, caller_frame));
            }
            let translated = self.scratch.substitutions.rewrite(
                &mut self.checker.typed.types,
                ty,
                0,
                &|r, n| translate(r, n, captured, caller_frame),
            );
            settled.types.insert(component, translated);
            settled
                .holes
                .extend(self.scratch.terms.translate_hole(component, translated));
        }
        settled.pending = pending;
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
            // A caller can finish a tuple before its closure resumes.
            // The canonical tuple then bypasses the translated field
            // hole. Give that field the same slot as its settled type.
            &|region, depth| match region {
                Region::Pending(_) => settled
                    .pending
                    .get(&region)
                    .map_or(region, |&index| Region::Bound { depth, index }),
                _ => region,
            },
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
        self.forward_input_requirements(
            (id, source, root),
            &mut flow,
            &settled.slots,
            origin,
            Some(creator.body),
        )
    }

    pub(super) fn forward_formed_requirements(
        &mut self,
        (id, source, root): (ClosureId, Site, Site),
        signature: TypeId,
        slots: &[(u32, Region)],
        (scope, captures): (&Scope, &CapturedRegions),
        facts: &super::TraversalFacts,
    ) -> Result<()> {
        let typed = &self.checker.typed;
        let Shape::Function { binders, .. } = typed.types.get(signature) else {
            unreachable!()
        };
        let mut flow =
            OutputSources::new(typed, (root, binders), &facts.regions, &facts.uses, false);
        self.add_formed_reborrows(root, facts, &mut flow);
        flow.index();
        let origin =
            |index| scope.caller_region(Region::Bound { depth: 0, index }, 0, captures, slots);
        self.forward_input_requirements((id, source, root), &mut flow, slots, origin, None)
    }

    // At this point the body has published its operations. Link an
    // explicit reborrow to the reference it dereferences, as the place
    // proof will do. A borrow of local storage has no such source.
    fn add_formed_reborrows(
        &self,
        root: Site,
        facts: &super::TraversalFacts,
        flow: &mut OutputSources,
    ) {
        use super::{Operation, RegionOrigin, Syntax, UnaryOp};

        let mut borrows = HashMap::default();
        for &fact in &facts.regions {
            let RegionFact::Variable {
                body,
                source,
                region,
                origin: RegionOrigin::ExpressionBorrow,
            } = fact
            else {
                continue;
            };
            if body == root
                && let Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, operand) =
                    self.checker.syntax(source)
            {
                let place = self.transparent(source.child(operand));
                borrows.insert(place, (source, region));
            }
        }
        if borrows.is_empty() {
            return;
        }
        for &(site, op) in &facts.operations {
            if let Operation::Dereference(ty) = op
                && let Some(&(source, region)) = borrows.get(&site)
                && let Shape::Reference(_, origin, _) = self.checker.typed.types.get(ty)
            {
                flow.provenance(source, origin, region);
            }
        }
    }

    fn forward_input_requirements(
        &mut self,
        (id, source, root): (ClosureId, Site, Site),
        flow: &mut OutputSources,
        slots: &[(u32, Region)],
        origin: impl Fn(u32) -> Option<Region>,
        deferred_creator: Option<Site>,
    ) -> Result<()> {
        let edges = collect_forwarded_edges(flow, slots, origin, self.checker, root)?;
        for (from, to, longer, shorter) in edges {
            if let Some(enclosing) = deferred_creator {
                self.checker
                    .typed
                    .regions
                    .push(RegionFact::ClosureRequirement {
                        body: root,
                        enclosing,
                        regions: [
                            RegionFact::pack_region(longer),
                            RegionFact::pack_region(shorter),
                        ],
                    });
            } else {
                self.require_predicate(source, Predicate::Region(longer, shorter));
            }
            self.checker
                .typed
                .contracts
                .signatures
                .entry(id.symbol())
                .or_default()
                .predicates
                .push((source, Predicate::Region(from, to)));
        }
        Ok(())
    }
}

impl Checker<'_> {
    /// Propagate any `ClosureRequirement`s emitted by resumed children onto
    /// `root` up to `root`'s creator when they involve a settled slot.
    pub(super) fn forward_child_settled_requirements(
        &mut self,
        (id, source, root): (ClosureId, Site, Site),
        settled: &Settled,
        creator: &Creator,
        published: (usize, usize),
        child_regions_start: usize,
    ) -> Result<()> {
        let has_child_requirement = self.typed.regions[child_regions_start..].iter().any(|fact| {
            matches!(fact, RegionFact::ClosureRequirement { enclosing, .. } if *enclosing == root)
        });
        if !has_child_requirement {
            return Ok(());
        }
        let binders = settled.binders + settled.added;
        let mut flow = OutputSources::new(
            &self.typed,
            (root, binders),
            &self.typed.regions[published.0..child_regions_start],
            &self.typed.contracts.uses[published.1..],
            false,
        );
        for &fact in &self.typed.regions[child_regions_start..] {
            if let RegionFact::ClosureRequirement {
                body,
                enclosing,
                regions,
            } = fact
                && enclosing == root
            {
                let [longer, shorter] = RegionFact::equality_regions(regions);
                flow.require_region(body, longer, shorter);
            }
        }
        flow.index();
        let origin = |slot: u32| {
            settled
                .slots
                .iter()
                .find(|&&(settled, _)| settled == slot)
                .map(|&(_, origin)| origin)
                .or_else(|| creator.origins.get(slot as usize).copied().flatten())
        };
        let edges = collect_forwarded_edges(&mut flow, &settled.slots, origin, self, root)?;
        let fact_body = self
            .typed
            .regions
            .last()
            .copied()
            .map_or(root, RegionFact::body);
        let predicates = &mut self
            .typed
            .contracts
            .signatures
            .entry(id.symbol())
            .or_default()
            .predicates;
        for (from, to, longer, shorter) in edges {
            let predicate = Predicate::Region(from, to);
            if predicates
                .iter()
                .any(|&(_, existing)| existing == predicate)
            {
                continue;
            }
            predicates.push((source, predicate));
            self.typed.regions.push(RegionFact::ClosureRequirement {
                body: fact_body,
                enclosing: creator.body,
                regions: [
                    RegionFact::pack_region(longer),
                    RegionFact::pack_region(shorter),
                ],
            });
        }
        Ok(())
    }
}

fn collect_forwarded_edges(
    flow: &mut OutputSources,
    slots: &[(u32, Region)],
    origin: impl Fn(u32) -> Option<Region>,
    checker: &Checker<'_>,
    root: Site,
) -> Result<Vec<(Region, Region, Region, Region)>> {
    let names = |region| {
        matches!(region, Region::Bound { depth: 0, index }
            if slots.iter().any(|&(slot, _)| slot == index))
    };
    let mut edges = Vec::new();
    // A callback can require a settled input to outlive 'static.
    // Only the creator knows whether the actual input satisfies it.
    flow.visit_enclosing_targets(|flow, target| {
        let shorter = match target {
            Region::Static => Region::Static,
            Region::Bound { depth: 0, index } => {
                let Some(shorter) = origin(index) else {
                    return Ok(());
                };
                shorter
            }
            _ => return Ok(()),
        };
        let target_settled = names(target);
        // Stop at the first universal on each path. Its own edges are
        // visited from that universal.
        let complete = flow.visit_while(target, |region| match region {
            Region::Bound { depth: 0, index } if region != target => {
                if let Some(longer) = origin(index)
                    && (target_settled || names(region))
                    && longer != shorter
                    && !edges.contains(&(region, target, longer, shorter))
                {
                    edges.push((region, target, longer, shorter));
                }
                false
            }
            Region::Static => region == target,
            _ => true,
        });
        if !complete {
            return Err(checker.error(root, "closure result region work budget exhausted"));
        }
        Ok(())
    })?;
    Ok(edges)
}
