use super::{
    Body, Class, ClosureId, DefId, HashMap, HashSet, List, Missing, NonZeroU32, OUTLIVES,
    Predicate, Region, RegionFact, RegionOrigin, Relation, Result, Shape, SignatureOrder, Site,
    Term, Terms, TypeId, TypedCrate, Walk, declarations, foreign_signature_regions_with,
};
use crate::names::types::FactResult;
use crate::names::types::regions::capture::{OutputSources, storage_anchors};
use crate::names::types::regions::substitute::{Substitution, shift};
use crate::source::output_index;
use std::cell::{Cell, RefCell};

// The body proof has a bounded, dense namespace for local and declaration
// variables. Shared inference gets separate names so two live proof scopes
// can carry the same type equation without sharing any local slots.
const FIRST_SHARED_INPUT: u32 = 1 << 31;

#[derive(Default)]
pub(in crate::names::types) struct SharedInputs {
    allocated: u32,
    witnesses: HashMap<ClosureId, HashSet<Region>>,
    dependent: HashMap<NonZeroU32, Site>,
    local_regions: HashMap<(Site, NonZeroU32), Region>,
    storage: Option<Box<HashSet<NonZeroU32>>>,
}

impl SharedInputs {
    fn slot(&mut self) -> Option<NonZeroU32> {
        let shared = NonZeroU32::new(FIRST_SHARED_INPUT.checked_add(self.allocated)?)?;
        self.allocated += 1;
        Some(shared)
    }

    fn allocate(&mut self, id: ClosureId) -> Option<NonZeroU32> {
        let shared = self.slot()?;
        self.witnesses
            .entry(id)
            .or_default()
            .insert(Region::Pending(shared));
        Some(shared)
    }

    fn allocate_storage(&mut self, owner: Site) -> Option<NonZeroU32> {
        let slot = self.slot()?;
        self.storage.get_or_insert_with(Box::default).insert(slot);
        self.dependent.insert(slot, owner);
        Some(slot)
    }

    pub(super) fn is_storage(&self, region: Region) -> bool {
        matches!(region, Region::Pending(slot) if self.storage.as_ref().is_some_and(|ids| ids.contains(&slot)))
    }

    pub(super) fn is_input_of(&self, owner: ClosureId, region: Region) -> bool {
        self.witnesses
            .get(&owner)
            .is_some_and(|inputs| inputs.contains(&region))
    }

    pub(super) fn take(&mut self, id: ClosureId) -> Option<HashSet<Region>> {
        self.witnesses.remove(&id)
    }
}

pub(in crate::names::types) fn is_shared_input(id: NonZeroU32) -> bool {
    id.get() >= FIRST_SHARED_INPUT
}

type JoinedInput = (Region, Option<NonZeroU32>, Vec<Region>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutlivesSource {
    Region(Region),
    Parameter(TypeId),
}

#[derive(Default)]
pub(super) struct CapturedRegions {
    first: Cell<u32>,
    imports: RefCell<Option<Imports>>,
    joined: RefCell<Vec<JoinedInput>>,
    writes: RefCell<Vec<(OutlivesSource, Region, Site)>>,
}

#[derive(Default)]
struct Imports {
    slots: HashMap<Region, u32>,
    origins: Vec<Option<Region>>,
}

pub(super) struct DeferredInputs {
    slots: HashMap<Region, Region>,
    pub(super) binders: u32,
}

impl DeferredInputs {
    pub(super) fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

impl CapturedRegions {
    pub(super) fn start(&self, first: u32) {
        self.first.set(first);
    }

    pub(super) fn public_end(&self) -> u32 {
        self.first.get()
    }

    pub(super) fn end(&self) -> u32 {
        self.first.get()
            + self.imports.borrow().as_ref().map_or(0, |imports| {
                crate::arena_index::offset(imports.origins.len())
            })
    }

    pub(super) fn has_imports(&self) -> bool {
        self.imports
            .borrow()
            .as_ref()
            .is_some_and(|imports| !imports.origins.is_empty())
    }

    pub(super) fn has_inferred_origins(&self) -> bool {
        self.imports.borrow().as_ref().is_some_and(|imports| {
            imports
                .slots
                .keys()
                .any(|region| matches!(region, Region::Pending(_)))
        })
    }

    pub(super) fn inferred_origin(&self, region: Region) -> bool {
        matches!(region, Region::Bound { depth: 0, index } if matches!(self.source(index), Some(Region::Pending(_))))
    }

    fn source(&self, slot: u32) -> Option<Region> {
        let index = slot.checked_sub(self.public_end())? as usize;
        self.imports
            .borrow()
            .as_ref()?
            .origins
            .get(index)
            .copied()
            .flatten()
    }

    pub(super) fn reserve_borrow(&self) -> Region {
        let mut imports = self.imports.borrow_mut();
        let origins = &mut imports.get_or_insert_with(Imports::default).origins;
        let index = crate::arena_index::offset(self.first.get() as usize + origins.len());
        origins.push(None);
        Region::Bound { depth: 0, index }
    }

    pub(super) fn bind_borrow(&self, slot: Region, origin: Region) -> Result<()> {
        let Region::Bound { depth: 0, index } = slot else {
            return Err(Missing("closure borrow slot").into());
        };
        let offset = index
            .checked_sub(self.public_end())
            .ok_or(Missing("closure borrow offset"))?;
        let mut imports = self.imports.borrow_mut();
        let entry = imports
            .as_mut()
            .and_then(|table| table.origins.get_mut(offset as usize))
            .ok_or(Missing("reserved closure borrow"))?;
        debug_assert!(entry.is_none());
        *entry = Some(origin);
        Ok(())
    }

    pub(super) fn join(&self, incoming: Vec<Region>) -> Region {
        self.join_input(None, incoming)
    }

    pub(super) fn join_input(&self, input: Option<NonZeroU32>, incoming: Vec<Region>) -> Region {
        let slot = self.reserve_borrow();
        self.joined.borrow_mut().push((slot, input, incoming));
        slot
    }

    pub(super) fn storage_write(&self, origin: Region, target: Region, site: Site) {
        self.writes
            .borrow_mut()
            .push((OutlivesSource::Region(origin), target, site));
    }

    pub(super) fn parameter_bound(&self, ty: TypeId, target: Region, site: Site) {
        self.writes
            .borrow_mut()
            .push((OutlivesSource::Parameter(ty), target, site));
    }

    fn storage_write_once(&self, origin: Region, target: Region, site: Site) {
        let origin = OutlivesSource::Region(origin);
        let mut writes = self.writes.borrow_mut();
        if !writes
            .iter()
            .any(|&(written, stored, _)| (written, stored) == (origin, target))
        {
            writes.push((origin, target, site));
        }
    }

    /// The finished body can relate enclosing regions that its result
    /// anchoring did not see: a call's selected obligations can equate the
    /// lifetime of a collected element with the result's, and an invariant
    /// result argument equates a result slot with its source. Send each edge
    /// between enclosing regions to the forming body, as rustc propagates a
    /// closure's region requirements, so the closure can assume it. A result
    /// slot chosen by the caller likewise gains each enclosing source.
    pub(super) fn forward_finished_requirements(
        &self,
        flow: &mut OutputSources,
        scope: &Scope,
        source: Site,
        nested: bool,
    ) -> bool {
        let mut complete = true;
        for (slot, _, incoming) in self.joined.borrow_mut().iter_mut() {
            let slot = *slot;
            complete &= flow.visit_while(slot, |region| {
                if region == slot || !scope.is_captured_storage(region, self) {
                    return true;
                }
                if !incoming.contains(&region) {
                    incoming.push(region);
                }
                false
            });
        }
        let visited = flow.visit_enclosing_targets(|flow, target| {
            if target != Region::Static && !scope.is_captured_storage(target, self) {
                return Ok(());
            }
            let inferred_target =
                self.inferred_origin(target) || scope.is_contextual_region(target);
            complete &= flow.visit_while(target, |region| {
                if region == target || !scope.is_captured_storage(region, self) {
                    return true;
                }
                // Stop at the first enclosing region on each path. Its own
                // sources are visited from that region.
                // An enclosing closure names its inferred lifetimes by
                // bound slots. Forward the constraint one frame at a time
                // so the body that chose those lifetimes can prove it.
                if nested
                    || inferred_target
                    || self.inferred_origin(region)
                    || scope.is_contextual_region(region)
                {
                    self.storage_write_once(region, target, source);
                }
                false
            });
            Ok(())
        });
        complete && visited.is_ok()
    }

    pub(super) fn form_joins(
        &self,
        body: &mut Body<'_, '_>,
        source: Site,
        id: ClosureId,
        scope: &Scope,
    ) -> Result<()> {
        for (slot, input, incoming) in self.joined.take() {
            let result = if let Some(input) = input {
                let (result, opened) = body.open_result_input(source, input)?;
                let inputs = body
                    .checker
                    .body_regions
                    .shared_closure_inputs
                    .as_deref()
                    .ok_or(Missing("shared closure input table"))?;
                let owner = *inputs
                    .dependent
                    .get(&input)
                    .ok_or(Missing("joined input owner"))?;
                if opened && body.closure_lexical.is_some() && body.regions.root != owner {
                    body.require_enclosing_argument(source, input, result);
                }
                result
            } else if incoming.is_empty() {
                // A result-only lifetime can be selected again when the
                // enclosing closure itself returns this value.
                body.region_var(source, RegionOrigin::ResultArgument)
            } else {
                body.region_var(source, RegionOrigin::Inference)
            };
            for region in incoming {
                let origin = scope.capture_origin(region, 0, self);
                body.require_predicate(source, Predicate::Region(origin, result));
                body.checker
                    .typed
                    .contracts
                    .signatures
                    .entry(id.symbol())
                    .or_default()
                    .predicates
                    .push((source, Predicate::Region(region, slot)));
            }
            self.bind_borrow(slot, result)?;
        }
        for (origin, target, site) in self.writes.take() {
            let storage = scope.capture_origin(target, 0, self);
            let (required, assumed) = match origin {
                OutlivesSource::Region(region) => {
                    let local = scope.capture_origin(region, 0, self);
                    body.require_capture_storage(storage, source);
                    (
                        Predicate::Region(local, storage),
                        Predicate::Region(region, target),
                    )
                }
                // Rigid parameters belong to the enclosing generic body.
                // Only the target lifetime changes between the two scopes.
                OutlivesSource::Parameter(ty) => {
                    (Predicate::Type(ty, storage), Predicate::Type(ty, target))
                }
            };
            body.require_predicate(source, required);
            body.checker
                .typed
                .contracts
                .signatures
                .entry(id.symbol())
                .or_default()
                .predicates
                .push((site, assumed));
        }
        Ok(())
    }

    pub(super) fn record_origins(
        &self,
        body: Site,
        enclosing: Site,
        scope: &Scope,
        facts: &mut Vec<RegionFact>,
    ) {
        let imports = self.imports.borrow();
        if imports.is_none() && scope.origins.is_empty() {
            return;
        }
        let first = self.public_end();
        // A written parameter can name a lexical lifetime without any
        // capture mentioning it directly. Its slot still participates in
        // equalities with inferred lifetimes of captured values.
        let inherited = (0..scope.lexical).map(|index| (index, Region::Bound { depth: 0, index }));
        let remapped = (first..)
            .zip(imports.iter().flat_map(|imports| &imports.origins))
            .filter_map(|(slot, origin)| {
                let origin = (*origin)?;
                match origin {
                    Region::Bound { depth: 0, .. } => Some((slot, origin)),
                    Region::Pending(id) if !is_shared_input(id) => Some((slot, origin)),
                    _ => None,
                }
            });
        // The expected callback signature may name a parent lifetime
        // that also occurs in a captured value under a different slot.
        let inputs = (scope.lexical..)
            .zip(scope.origins.iter().copied())
            .filter(|&(_, region)| matches!(region, Region::Pending(id) if !is_shared_input(id)));
        let mut origins = inherited.chain(inputs).chain(remapped).peekable();
        let Some(first) = origins.next() else { return };
        if origins.peek().is_none() && scope.origins.is_empty() {
            return;
        }
        facts.extend(std::iter::once(first).chain(origins).map(|(slot, origin)| {
            RegionFact::ClosureCapture {
                body,
                enclosing,
                slot,
                origin: RegionFact::pack_region(origin),
            }
        }));
    }

    pub(super) fn import(&self, scope: &Scope, region: Region, nesting: u32) -> Region {
        let origin = match region {
            Region::Bound { depth, index } if depth >= nesting => {
                if depth == nesting && index < scope.lexical {
                    // Lexical slots already have their enclosing indices.
                    // Record that the closure imports regions without an
                    // additional map entry for each identity mapping.
                    self.imports
                        .borrow_mut()
                        .get_or_insert_with(Imports::default);
                    return region;
                }
                Region::Bound {
                    depth: depth - nesting,
                    index,
                }
            }
            Region::Pending(id) => {
                if nesting != 0 && is_shared_input(id) {
                    return region;
                }
                let mapped = scope.import_pending(region, nesting);
                if mapped != region {
                    return mapped;
                }
                region
            }
            _ => return region,
        };
        let first = self.public_end();
        let mut imports = self.imports.borrow_mut();
        let Imports { slots, origins } = imports.get_or_insert_with(Imports::default);
        let index = *slots.entry(origin).or_insert_with(|| {
            let index = crate::arena_index::offset(first as usize + origins.len());
            origins.push(Some(origin));
            index
        });
        Region::Bound {
            depth: nesting,
            index,
        }
    }
}

impl super::Lexical<'_> {
    // An inferred callable can have a known result lifetime before
    // the type using it is known. Import that lifetime from its actual
    // owner through each intervening closure, as for a concrete capture.
    fn import_call_region(&self, owner: Site, region: Region, depth: u32) -> Option<Region> {
        let origin = if self.body == owner {
            region
        } else {
            self.enclosing?.import_call_region(owner, region, depth)?
        };
        Some(self.regions.import(self.signature, origin, depth))
    }
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn open_deferred_callable_signature(
        &mut self,
        site: Site,
        signature: Term,
        binders: u32,
        owner: Option<Site>,
    ) -> Result<Term> {
        self.open_call_binders(site, binders);
        let arguments = std::mem::take(&mut self.scratch.call_binders);
        let env = Substitution {
            arguments: &arguments,
            captures: &[],
            remove_binder: true,
        };
        let lexical = self.closure_lexical.take();
        let enclosing = owner.filter(|&owner| owner != self.regions.root);
        let map = |region, depth| {
            if matches!(region, Region::Bound { depth: found, index } if found == depth && index >= binders)
            {
                return None;
            }
            let imported = if let Some(owner) = enclosing
                && (matches!(region, Region::Pending(_))
                    || matches!(region, Region::Bound { depth: found, .. } if found > depth))
            {
                lexical
                    .as_ref()?
                    .import_call_region(owner, region, depth + 1)?
            } else {
                region
            };
            Some(env.region(imported, depth))
        };
        let opened = self.map_deferred_closure_signature(site, signature, 0, &map);
        self.closure_lexical = lexical;
        self.scratch.call_binders = arguments;
        opened.map(|(signature, _)| signature)
    }

    pub(super) fn export_closure_inputs(
        &mut self,
        signature: Term,
        facts: &[RegionFact],
        (parameter_end, binders): (usize, u32),
        owned: &mut Vec<(NonZeroU32, Option<Region>)>,
    ) -> DeferredInputs {
        let mut exported = DeferredInputs {
            slots: HashMap::default(),
            binders,
        };
        // A call or written parameter annotation can introduce a pending
        // lifetime that appears in the deferred closure's inputs.
        let call_regions = facts
            .iter()
            .enumerate()
            .any(|(index, fact)| {
                matches!(
                    fact,
                    RegionFact::Variable {
                        origin: RegionOrigin::CallArgument
                            | RegionOrigin::ResultArgument
                            | RegionOrigin::Annotation
                            | RegionOrigin::Inference,
                        ..
                    } if index >= parameter_end
                        || matches!(
                            fact,
                            RegionFact::Variable {
                                origin: RegionOrigin::Annotation,
                                ..
                            }
                        )
                )
            })
            .then(|| {
                let (
                    signature,
                    Some(Shape::Function {
                        parameters, result, ..
                    }),
                ) = self.shape(signature)
                else {
                    unreachable!()
                };
                let terms = &self.scratch.terms;
                let types = &self.checker.typed.types;
                let inputs: Vec<_> = (0..terms.list_len(types, signature, parameters))
                    .map(|index| terms.list_child(types, signature, parameters, index))
                    .collect();
                let mut input_regions = HashSet::default();
                let mut caller_regions = HashSet::default();
                for input in inputs {
                    let regions = self.pending_signature_regions(input);
                    match self.shape(input).1 {
                        Some(Shape::Aggregate(..)) => {
                            caller_regions.extend(regions.iter().copied());
                        }
                        Some(Shape::Reference(_, _, referent)) => {
                            // In `|i: &mut _|` or an inferred `&mut &'a str`, the
                            // outer borrow is late bound while lifetimes inside the
                            // referent belong to the caller.
                            caller_regions.extend(self.pending_signature_regions(referent));
                        }
                        _ => {}
                    }
                    input_regions.extend(regions);
                }
                let outputs = self
                    .pending_signature_regions(result)
                    .into_iter()
                    .collect::<HashSet<_>>();
                (input_regions, outputs, caller_regions)
            });
        for (index, &fact) in facts.iter().enumerate() {
            let RegionFact::Variable {
                source,
                region: Region::Pending(input),
                origin,
                ..
            } = fact
            else {
                continue;
            };
            let region = Region::Pending(input);
            let pattern = index < parameter_end && matches!(origin, RegionOrigin::PatternInput);
            let written_annotation =
                index < parameter_end && matches!(origin, RegionOrigin::Annotation);
            let from_call = matches!(
                origin,
                RegionOrigin::CallArgument
                    | RegionOrigin::ResultArgument
                    | RegionOrigin::Annotation
                    | RegionOrigin::Inference
            ) && call_regions
                .as_ref()
                .is_some_and(|(inputs, _, _)| inputs.contains(&region));
            if pattern || from_call {
                // Reference patterns, written parameter annotations, inferred
                // nominal inputs, borrowed referents, and inputs shared with
                // the result keep the caller's inference slots. Other
                // input-only slots supplied by calls can open separately.
                let caller_inferred = pattern
                    || written_annotation
                    || call_regions.as_ref().is_some_and(|(_, outputs, caller)| {
                        outputs.contains(&region) || caller.contains(&region)
                    });
                let (public, creator_origin) = if caller_inferred {
                    let inferred = self.region_var(source, RegionOrigin::Inference);
                    (inferred, Some(inferred))
                } else {
                    let index = exported.binders;
                    exported.binders += 1;
                    (Region::Bound { depth: 0, index }, None)
                };
                owned.push((input, creator_origin));
                exported.slots.insert(region, public);
            }
        }
        exported
    }

    pub(in crate::names::types::body) fn late_closure_argument_owner(
        &self,
        shape: Option<Shape<Term>>,
    ) -> Option<ClosureId> {
        let Some(Shape::Closure(id, ..)) = shape else {
            return None;
        };
        let owner = self
            .checker
            .typed
            .closure_signature_owners
            .as_ref()?
            .get(&id)?;
        (owner.deferred && owner.body == self.regions.root).then_some(id)
    }

    pub(in crate::names::types::body) fn shared_closure_argument_owner(
        &self,
        shape: Option<Shape<Term>>,
    ) -> Option<ClosureId> {
        let Some(Shape::Closure(id, ..)) = shape else {
            return None;
        };
        let owner = self
            .checker
            .typed
            .closure_signature_owners
            .as_ref()?
            .get(&id)?;
        (owner.deferred && owner.body != self.regions.root && self.closure_lexical.is_some())
            .then_some(id)
    }

    pub(in crate::names::types::body) fn has_shared_closure_inputs(
        &self,
        shape: Option<Shape<Term>>,
    ) -> bool {
        let Some(Shape::Closure(id, ..)) = shape else {
            return false;
        };
        self.checker
            .body_regions
            .shared_closure_inputs
            .as_deref()
            .is_some_and(|inputs| inputs.witnesses.contains_key(&id))
    }

    pub(in crate::names::types::body) fn shared_input_count(&self) -> u32 {
        self.checker
            .body_regions
            .shared_closure_inputs
            .as_deref()
            .map_or(0, |inputs| inputs.allocated)
    }

    pub(in crate::names::types::body) fn imported_closure_regions(&self) -> u32 {
        self.closure_lexical
            .as_ref()
            .map_or(0, |lexical| lexical.regions.end())
    }

    pub(in crate::names::types::body) fn retain_shared_result_inputs(
        &mut self,
        closure: ClosureId,
        previous: u32,
        result: Term,
    ) -> Result<()> {
        if previous == self.shared_input_count() {
            return Ok(());
        }
        let regions = self.pending_signature_regions(result);
        let owner = self
            .checker
            .typed
            .closure_signature_owners
            .as_deref()
            .and_then(|owners| owners.get(&closure))
            .ok_or(Missing("closure signature owner"))?
            .body;
        let inputs = self
            .checker
            .body_regions
            .shared_closure_inputs
            .as_deref_mut()
            .ok_or(Missing("shared closure input table"))?;
        let Some(witnesses) = inputs.witnesses.get(&closure) else {
            return Ok(());
        };
        inputs
            .dependent
            .extend(regions.into_iter().filter_map(|region| match region {
                Region::Pending(id) if witnesses.contains(&region) => Some((id, owner)),
                _ => None,
            }));
        Ok(())
    }

    pub(super) fn is_result_input(&self, input: NonZeroU32) -> bool {
        self.checker
            .body_regions
            .shared_closure_inputs
            .as_deref()
            .is_some_and(|inputs| inputs.dependent.contains_key(&input))
    }

    fn open_result_input(&mut self, site: Site, input: NonZeroU32) -> Result<(Region, bool)> {
        let key = (self.regions.root, input);
        let inputs = self
            .checker
            .body_regions
            .shared_closure_inputs
            .as_deref()
            .ok_or(Missing("shared closure input table"))?;
        if let Some(&local) = inputs.local_regions.get(&key) {
            return Ok((local, false));
        }
        let storage = inputs.is_storage(Region::Pending(input));
        let local = self.region_var(site, RegionOrigin::CallArgument);
        self.checker
            .body_regions
            .shared_closure_inputs
            .as_deref_mut()
            .ok_or(Missing("shared closure input table"))?
            .local_regions
            .insert(key, local);
        if storage {
            self.checker
                .typed
                .regions
                .push(RegionFact::ClosureArgument {
                    body: self.regions.root,
                    shared: input,
                    local: RegionFact::pack_region(local),
                });
        }
        Ok((local, true))
    }

    pub(super) fn open_capture_storage(
        &mut self,
        owner: Site,
        source: Site,
    ) -> Result<(Region, Region)> {
        let inputs = self
            .checker
            .body_regions
            .shared_closure_inputs
            .get_or_insert_with(Box::default);
        let slot = inputs.allocate_storage(owner).ok_or_else(|| {
            self.checker
                .error(source, "closure region work budget exhausted")
        })?;
        let (local, _) = self.open_result_input(source, slot)?;
        self.require_enclosing_argument(source, slot, local);
        Ok((Region::Pending(slot), local))
    }

    pub(in crate::names::types::body) fn open_shared_closure_inputs(
        &mut self,
        id: ClosureId,
        site: Site,
        signature: TypeId,
        slots: u32,
        accepts_locals: bool,
    ) -> Result<TypeId> {
        let typed = &self.checker.typed;
        let shape = typed.types.get(signature);
        let Shape::Function { binders, .. } = shape else {
            unreachable!()
        };
        let witnesses = self
            .checker
            .body_regions
            .shared_closure_inputs
            .as_deref()
            .and_then(|inputs| inputs.witnesses.get(&id));
        let walk = &mut self.scratch.region_types;
        let mut first = None;
        let mut extra = Vec::new();
        if foreign_signature_regions_with(typed, walk, signature, slots, |id| {
            if !is_shared_input(id) {
                return !accepts_locals;
            }
            if witnesses.is_some_and(|witnesses| witnesses.contains(&Region::Pending(id))) {
                match first {
                    None => first = Some(id),
                    Some(first) if id != first => extra.push(id),
                    _ => {}
                }
                return false;
            }
            true
        }) {
            return Err(self
                .checker
                .error(site, "closure signature has an unresolved lifetime"));
        }
        let Some(first) = first else {
            return Ok(signature);
        };
        let crosses_scope = self.closure_lexical.is_some()
            && self
                .checker
                .typed
                .closure_signature_owners
                .as_deref()
                .and_then(|owners| owners.get(&id))
                .is_some_and(|owner| owner.body != self.regions.root);
        let mut open = |id| -> Result<_> {
            let (region, opened) = if self.is_result_input(id) {
                self.open_result_input(site, id)?
            } else {
                (self.region_var(site, RegionOrigin::CallArgument), true)
            };
            if opened && crosses_scope {
                self.require_enclosing_argument(site, id, region);
            }
            Ok((id, region))
        };
        let single;
        let multiple;
        let replacements = if extra.is_empty() {
            single = [open(first)?];
            single.as_slice()
        } else {
            extra.push(first);
            extra.sort_unstable();
            extra.dedup();
            multiple = extra.into_iter().map(open).collect::<Result<Vec<_>>>()?;
            multiple.as_slice()
        };
        Ok(self.scratch.substitutions.map_signature(
            &mut self.checker.typed.types,
            shape,
            binders,
            &|region, _| {
                if let Region::Pending(id) = region
                    && let Ok(index) = replacements.binary_search_by_key(&id, |&(id, _)| id)
                {
                    return replacements[index].1;
                }
                region
            },
            SignatureOrder::Inputs,
        ))
    }

    pub(in crate::names::types::body) fn relate_shared_closure_argument(
        &mut self,
        id: ClosureId,
        site: Site,
        actual: Term,
        expected: Term,
        in_owner: bool,
    ) -> Result<bool> {
        if self.shape(expected).1.is_some() {
            return Ok(false);
        }
        let known = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, actual)
            .map_err(|failure| self.checker.error(site, failure.message()))?;
        let typed = &self.checker.typed;
        let Some(actual) = known.filter(|&ty| typed.types.has_regions(ty)) else {
            return Ok(false);
        };
        let walk = &mut self.scratch.region_types;
        let scope = (self.regions.next, self.universal_slots);
        let endpoints: Vec<_> = walk
            .summary(typed, actual)
            .free
            .iter()
            .copied()
            .filter(|&region| input_endpoint(region, scope))
            .collect();
        let mut names = HashMap::default();
        for local in endpoints {
            let shared = self
                .checker
                .body_regions
                .shared_closure_inputs
                .get_or_insert_with(Box::default)
                .allocate(id);
            let Some(shared) = shared else {
                return Err(self
                    .checker
                    .error(site, "closure input region work budget exhausted"));
            };
            let (region, _) = self.open_result_input(site, shared)?;
            self.checker
                .typed
                .regions
                .push(RegionFact::ClosureArgument {
                    body: self.regions.root,
                    shared,
                    local: RegionFact::pack_region(region),
                });
            if in_owner {
                // The first invocation in the signature's owner fixes an
                // inferred operand region there. A nested caller must prove
                // that its operand supplies that same region.
                self.checker
                    .body_regions
                    .shared_closure_inputs
                    .as_deref_mut()
                    .ok_or(Missing("shared closure inputs"))?
                    .dependent
                    .insert(shared, self.regions.root);
            } else {
                self.require_enclosing_argument(site, shared, region);
            }
            names.insert(local, Region::Pending(shared));
        }
        if names.is_empty() {
            return Ok(false);
        }
        self.scratch.substitutions.reset();
        let imported = self.scratch.substitutions.rewrite(
            &mut self.checker.typed.types,
            actual,
            0,
            &|region, depth| {
                let local = match region {
                    Region::Bound {
                        depth: binder,
                        index,
                    } => {
                        let Some(depth) = binder.checked_sub(depth) else {
                            return region;
                        };
                        Region::Bound { depth, index }
                    }
                    _ => region,
                };
                names.get(&local).copied().unwrap_or(region)
            },
        );
        self.relate(imported.into(), expected, Relation::Equal, site)?;
        self.record_shape_coercion(site, actual.into(), imported.into());
        Ok(true)
    }

    pub(in crate::names::types::body) fn defer_closure_result_hint(
        &mut self,
        result: Term,
        hint: Option<Term>,
    ) -> bool {
        // An input can share the result's type hole. Let operands supply
        // its reference regions before applying the result context.
        hint.is_some_and(|hint| matches!(self.shape(hint).1, Some(Shape::Reference(..))))
            && self.shape(result).1.is_none()
    }

    pub(in crate::names::types::body) fn shared_signature_owner(
        &self,
        shape: Option<Shape<Term>>,
    ) -> Option<Site> {
        let Some(Shape::Closure(id, ..)) = shape else {
            return None;
        };
        self.checker
            .typed
            .closure_signature_owners
            .as_ref()?
            .get(&id)
            .filter(|owner| owner.shared)
            .map(|owner| owner.body)
    }

    pub(in crate::names::types::body) fn late_closure_input_witnesses(
        &mut self,
        goal: &declarations::traits::Goal,
    ) -> Option<(ClosureId, Vec<Region>)> {
        use declarations::generics::Argument;
        let (_, subject) = self.shape(goal.subject);
        let id = self.late_closure_argument_owner(subject)?;
        let [Argument::Type(required)] = goal.arguments[..] else {
            return None;
        };
        let (required, shape) = self.shape(required);
        let (list, depth) = match shape {
            Some(Shape::Function { parameters, .. }) => (parameters, 1),
            Some(Shape::Tuple(parameters)) => (parameters, 0),
            _ => return None,
        };
        let typed = &self.checker.typed;
        let terms = &self.scratch.terms;
        let walk = &mut self.scratch.region_types;
        let scope = (self.regions.next, self.universal_slots);
        let count = terms.list_len(&typed.types, required, list);
        let mut endpoints = Vec::new();
        for index in 0..count {
            let term = terms.list_child(&typed.types, required, list, index);
            if let Some(ty) = terms.find_root(term).concrete()
                && typed.types.has_regions(ty)
            {
                endpoints.extend(walk.summary(typed, ty).free.iter().filter_map(|&region| {
                    let region = match region {
                        Region::Bound {
                            depth: found,
                            index,
                        } if found == depth => Region::Bound { depth: 0, index },
                        Region::Bound { .. } => return None,
                        other => other,
                    };
                    input_endpoint(region, scope).then_some(region)
                }));
            }
        }
        (!endpoints.is_empty() && !walk.exhausted).then_some((id, endpoints))
    }

    pub(in crate::names::types::body) fn retain_late_closure_argument(
        &mut self,
        closure: ClosureId,
        source: Site,
        actual: Term,
    ) -> Result<()> {
        let actual = self.scratch.terms.find_root(actual);
        let ty = if let Some(ty) = actual.concrete() {
            Some(ty)
        } else {
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, actual)
                .map_err(|failure| self.checker.error(source, failure.message()))?
        };
        let scope = (self.regions.next, self.universal_slots);
        let Some(ty) = ty else {
            // An argument can already carry a borrow when its referent is
            // still awaiting inference, for example an integer before
            // defaulting. Save only the visible caller endpoints.
            let regions = self.signature_regions(actual, |region| input_endpoint(region, scope));
            if !regions.is_empty() {
                self.scratch
                    .late_closure_inputs
                    .get_or_insert_with(Box::default)
                    .entry(closure)
                    .or_default()
                    .extend(regions);
            }
            return Ok(());
        };
        if !self.checker.typed.types.has_regions(ty) {
            return Ok(());
        }
        let walk = &mut self.scratch.region_types;
        for &region in &walk.summary(&self.checker.typed, ty).free {
            if input_endpoint(region, scope) {
                self.scratch
                    .late_closure_inputs
                    .get_or_insert_with(Box::default)
                    .entry(closure)
                    .or_default()
                    .insert(region);
            }
        }
        Ok(())
    }

    pub(super) fn import_late_closure_inputs(
        &mut self,
        source: Site,
        signature: TypeId,
        witnessed: Option<&HashSet<Region>>,
        (lexical_slots, owned_inputs): (u32, &[(NonZeroU32, Option<Region>)]),
        mut creator: Option<&mut super::settled::Creator>,
    ) -> (TypeId, HashMap<Region, u32>) {
        let mut inputs = HashMap::default();
        if witnessed.is_none() && owned_inputs.is_empty() {
            return (signature, inputs);
        }
        let typed = &mut self.checker.typed;
        if !typed.types.has_regions(signature) {
            return (signature, inputs);
        }
        let shape = typed.types.get(signature);
        let Shape::Function {
            binders,
            parameters,
            ..
        } = shape
        else {
            unreachable!()
        };
        let mut new_slots = 0;
        for &input in typed.types.lists.get(parameters) {
            for &region in &self.scratch.region_types.summary(typed, input).free {
                let witnessed = witnessed.is_some_and(|witnessed| witnessed.contains(&region));
                if let Region::Bound { depth: 0, index } = region
                    && index < lexical_slots
                    && witnessed
                {
                    inputs.insert(region, index);
                } else if let Region::Pending(id) = region {
                    let owned = owned_inputs
                        .binary_search_by_key(&id, |&(owned, _)| owned)
                        .ok()
                        .map(|index| owned_inputs[index].1);
                    if !(owned.is_some() || witnessed && id >= self.regions.next) {
                        continue;
                    }
                    inputs.entry(region).or_insert_with(|| {
                        let slot = binders + new_slots;
                        new_slots += 1;
                        let body = self.regions.root;
                        // Both routes prove the input with its own universal.
                        let fact = if let Some(creator_origin) = owned {
                            if let Some(origin) = creator_origin
                                && let Some(creator) = creator.as_deref_mut()
                            {
                                creator.record_origin(slot, origin);
                            }
                            RegionFact::equality(
                                body,
                                source,
                                region,
                                Region::Bound {
                                    depth: 0,
                                    index: slot,
                                },
                            )
                        } else {
                            RegionFact::ClosureInput {
                                body,
                                caller: id,
                                slot,
                            }
                        };
                        typed.regions.push(fact);
                        slot
                    });
                }
            }
        }
        if new_slots == 0 {
            return (signature, inputs);
        }
        self.universal_slots = self.universal_slots.max(binders + new_slots);
        let replace = |region, depth| {
            if let Region::Pending(_) = region
                && let Some(&index) = inputs.get(&region)
            {
                return Region::Bound { depth, index };
            }
            region
        };
        let signature = self.scratch.substitutions.map_signature(
            &mut typed.types,
            shape,
            binders + new_slots,
            &replace,
            SignatureOrder::Inputs,
        );
        (signature, inputs)
    }

    pub(super) fn bind_inferred_closure_inputs(
        &mut self,
        signature: TypeId,
        source: Site,
        first_fact: usize,
        infer_ordinary: bool,
    ) -> Result<(TypeId, Vec<u32>)> {
        let typed = &self.checker.typed;
        let shared = self.checker.body_regions.shared_closure_inputs.as_deref();
        if !typed.types.has_regions(signature) || !infer_ordinary && shared.is_none() {
            return Ok((signature, Vec::new()));
        }
        let shape = typed.types.get(signature);
        let Shape::Function {
            binders,
            parameters,
            result,
            ..
        } = shape
        else {
            unreachable!()
        };
        let mut regions = HashMap::default();
        let mut storage = Vec::new();
        let mut next = binders;
        let mut anchors = None;
        let mut inferred_referents = HashSet::default();
        for &input in typed.types.lists.get(parameters) {
            // In `|i: &mut _|`, the outer borrow is late bound. A call
            // that fills the hole with Input<'a> does not quantify 'a
            // too. The caller supplies the referent, even when the
            // callback returns no borrow.
            let borrowed = matches!(
                typed.types.get(input),
                Shape::Reference(_, Region::Bound { depth: 0, .. }, _)
            );
            for &region in &self.scratch.region_types.summary(typed, input).free {
                if let Region::Pending(id) = region {
                    let owned_storage = is_shared_input(id)
                        && shared.is_some_and(|inputs| {
                            inputs.is_storage(region)
                                && inputs.dependent.get(&id) == Some(&self.regions.root)
                        });
                    if !infer_ordinary && !owned_storage {
                        continue;
                    }
                    if borrowed {
                        inferred_referents.insert(region);
                    }
                    if let std::collections::hash_map::Entry::Vacant(entry) = regions.entry(region)
                    {
                        // Keep the capture's lifetime in the public signature.
                        // A new universal would let callers choose an unrelated key.
                        let bound = if binders == 0 {
                            None
                        } else {
                            let root = self.regions.root;
                            let facts = &typed.regions[first_fact..];
                            let known = anchors.get_or_insert_with(|| {
                                storage_anchors(typed, root, binders, facts)
                            });
                            known.get(&region).copied()
                        };
                        let slot = bound.unwrap_or_else(|| {
                            let slot = next;
                            next += 1;
                            slot
                        });
                        entry.insert(slot);
                        if owned_storage {
                            storage.push((slot, id));
                        }
                    }
                }
            }
        }
        if regions.is_empty() {
            return Ok((signature, Vec::new()));
        }
        let mut outputs = HashSet::default();
        if typed.types.has_regions(result) {
            outputs.extend(
                self.scratch
                    .region_types
                    .summary(typed, result)
                    .free
                    .iter()
                    .copied(),
            );
        }
        // A nested capture can introduce a region for storage held in
        // this closure's parameter. Bind its local view in this body.
        let mut caller_slots = Vec::new();
        for &(index, id) in &storage {
            let (local, _) = self.open_result_input(source, id)?;
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                source,
                local,
                Region::Bound { depth: 0, index },
            ));
            if outputs.contains(&Region::Pending(id)) {
                caller_slots.push(index);
            }
        }
        // Only regions introduced in this body may become its input
        // universals. Inference may also have shared terms with the parent.
        let typed = &mut self.checker.typed;
        let mut owned = storage.len();
        for index in first_fact..typed.regions.len() {
            if let RegionFact::Variable {
                body,
                region,
                origin,
                ..
            } = typed.regions[index]
                && body == self.regions.root
                && let Some(&index) = regions.get(&region)
            {
                owned += 1;
                if index < binders {
                    continue;
                }
                if matches!(
                    origin,
                    RegionOrigin::CallArgument
                        | RegionOrigin::ResultArgument
                        | RegionOrigin::Inference
                ) && (outputs.contains(&region) || inferred_referents.contains(&region))
                {
                    caller_slots.push(index);
                }
                typed.regions.push(RegionFact::equality(
                    body,
                    source,
                    region,
                    Region::Bound { depth: 0, index },
                ));
            }
        }
        if owned != regions.len() || self.scratch.region_types.exhausted {
            return Err(self
                .checker
                .error(source, "closure signature has an unresolved lifetime"));
        }
        caller_slots.sort_unstable();
        self.scratch.substitutions.reset();
        let signature = self.scratch.substitutions.map_signature(
            &mut typed.types,
            shape,
            next,
            &|region, depth| {
                regions
                    .get(&region)
                    .map_or(region, |&index| Region::Bound { depth, index })
            },
            SignatureOrder::Inputs,
        );
        Ok((signature, caller_slots))
    }
}

fn input_endpoint(region: Region, (next, universals): (NonZeroU32, u32)) -> bool {
    match region {
        Region::Pending(caller) => caller < next,
        Region::Bound { depth: 0, index } => index < universals,
        _ => false,
    }
}

pub(super) struct Scope {
    pub(super) names: Option<declarations::ClosureNames>,
    pub(super) consuming: bool,
    lexical: u32,
    pending: Option<Box<HashMap<Region, u32>>>,
    origins: Vec<Region>,
}

impl Scope {
    pub(super) fn is_captured_storage(&self, region: Region, captures: &CapturedRegions) -> bool {
        // Captured fields can be declared with an enclosing lifetime.
        // Contextual inputs and capture slots also have enclosing origins.
        matches!(region, Region::Bound { depth: 0, .. })
            && self.has_capture_origin(region, captures)
    }

    pub(super) fn has_contextual_regions(&self) -> bool {
        !self.origins.is_empty()
    }

    pub(super) fn is_contextual_region(&self, region: Region) -> bool {
        matches!(region, Region::Bound { depth: 0, index } if (self.lexical..self.imported()).contains(&index))
    }

    pub(super) fn new(
        typed: &TypedCrate,
        walk: &mut Walk,
        (lexical, names, consuming): (u32, Option<declarations::ClosureNames>, bool),
        context: Option<(Term, &Terms)>,
        inputs: Option<&[Option<TypeId>]>,
    ) -> Self {
        let mut scope = Self {
            names,
            consuming,
            lexical,
            pending: None,
            origins: Vec::new(),
        };
        let mut import = |region| {
            if matches!(region, Region::Pending(_)) {
                scope
                    .pending
                    .get_or_insert_with(Box::default)
                    .entry(region)
                    .or_insert_with(|| {
                        let index = crate::arena_index::offset(
                            scope.lexical as usize + scope.origins.len(),
                        );
                        scope.origins.push(region);
                        index
                    });
            }
        };
        if let Some((hint, terms)) = context {
            let hint = terms.find_root(hint);
            if let Some(ty) = hint.concrete() {
                if typed.types.has_regions(ty) {
                    walk.summary(typed, ty)
                        .free
                        .iter()
                        .copied()
                        .for_each(&mut import);
                }
            } else if let Some(Shape::Function {
                parameters, result, ..
            }) = terms.shape(&typed.types, hint)
            {
                let inputs = (0..terms.list_len(&typed.types, hint, parameters))
                    .map(|index| terms.list_child(&typed.types, hint, parameters, index));
                // Open parameters can contain regions from known portions
                // of their type, such as a borrowed iterator in a wrapper.
                for term in inputs.chain(std::iter::once(result)) {
                    super::return_places::visit_component_regions(
                        typed,
                        terms,
                        walk,
                        term,
                        &mut import,
                    );
                }
            }
        }
        for &ty in inputs.into_iter().flatten().flatten() {
            if typed.types.has_regions(ty) {
                walk.summary(typed, ty)
                    .free
                    .iter()
                    .copied()
                    .for_each(&mut import);
            }
        }
        scope
    }

    pub(super) fn imported(&self) -> u32 {
        crate::arena_index::offset(self.lexical as usize + self.origins.len())
    }

    pub(super) fn lexical(&self) -> u32 {
        self.lexical
    }

    pub(super) fn retain_receiver_premises(
        &self,
        body: Site,
        aliases: Option<&HashMap<NonZeroU32, Option<NonZeroU32>>>,
        facts: &mut Vec<RegionFact>,
    ) {
        let Some(aliases) = aliases else { return };
        facts.extend(
            self.origins
                .iter()
                .zip(self.lexical..)
                .filter_map(|(origin, input)| {
                    let Region::Pending(origin) = origin else {
                        return None;
                    };
                    let lexical = aliases.get(origin).copied().flatten()?.get() - 1;
                    // Keep the caller's inference slot in the public signature. In
                    // the child, its imported slot names the receiver's lexical region.
                    (lexical < self.lexical).then_some(RegionFact::ClosureReceiver {
                        body,
                        lexical,
                        input,
                    })
                }),
        );
    }

    pub(super) fn constrain_receiver_inputs(
        &self,
        (call, body, child): (Site, Site, Site),
        captures: &CapturedRegions,
        aliases: Option<&HashMap<NonZeroU32, Option<NonZeroU32>>>,
        facts: &mut Vec<RegionFact>,
        typed: &mut TypedCrate,
        inputs: Option<&SharedInputs>,
    ) {
        let inferred = |region| {
            matches!(region, Region::Pending(id)
            if aliases.and_then(|names| names.get(&id)) == Some(&None))
        };
        let receiver = aliases.is_some() && self.origins.iter().copied().any(inferred);
        if !receiver && inputs.is_none_or(|inputs| inputs.storage.is_none()) {
            return;
        }
        let origin = |slot| {
            if slot < self.lexical {
                Some(Region::Bound {
                    depth: 0,
                    index: slot,
                })
            } else if slot < self.imported() {
                Some(self.origins[(slot - self.lexical) as usize])
            } else {
                captures.source(slot)
            }
        };
        let mut required = Vec::new();
        let mut anchors = None;
        for &fact in &*facts {
            let (a, b, storage) = match fact {
                RegionFact::Equal { body, regions, .. } if receiver && body == child => {
                    let [
                        Region::Bound { depth: 0, index: a },
                        Region::Bound { depth: 0, index: b },
                    ] = RegionFact::equality_regions(regions)
                    else {
                        continue;
                    };
                    (a, b, false)
                }
                RegionFact::ClosureArgument {
                    body,
                    shared,
                    local,
                } if body == child
                    && inputs.is_some_and(|inputs| inputs.is_storage(Region::Pending(shared))) =>
                {
                    let Region::Bound { depth: 0, index: b } = RegionFact::unpack_region(local)
                    else {
                        continue;
                    };
                    let Some(&a) = anchors
                        .get_or_insert_with(|| storage_anchors(typed, child, captures.end(), facts))
                        .get(&Region::Pending(shared))
                    else {
                        continue;
                    };
                    (a, b, true)
                }
                _ => continue,
            };
            let (a, b) = (a.min(b), a.max(b));
            if let Some((left, right)) = origin(a).zip(origin(b))
                && (storage || inferred(left) || inferred(right))
                && a != b
            {
                required.push((a, b, left, right));
            }
        }
        required.sort_unstable_by_key(|&(a, b, ..)| (a, b));
        required.dedup();
        for (a, b, left, right) in required {
            // Both slots have enclosing origins. Require their equality
            // there before using it as a premise inside the callback.
            facts.push(RegionFact::ClosureReceiver {
                body: child,
                lexical: a,
                input: b,
            });
            if left != right {
                typed
                    .regions
                    .push(RegionFact::equality(body, call, left, right));
            }
        }
    }

    pub(super) fn input(&self, body: &mut Body<'_, '_>, input: TypeId) -> TypeId {
        if self.pending.is_none() {
            return input;
        }
        body.scratch.substitutions.reset();
        body.scratch.substitutions.rewrite(
            &mut body.checker.typed.types,
            input,
            0,
            &|region, depth| self.import_pending(region, depth),
        )
    }

    pub(super) fn context(
        &self,
        body: &mut Body<'_, '_>,
        source: Site,
        hint: Option<Term>,
    ) -> Result<Option<Term>> {
        let imported = self.imported();
        let Some(term) = hint else { return Ok(None) };
        let (term, shape) = body.shape(term);
        let Some(Shape::Function { binders, .. }) = shape else {
            return Ok(hint);
        };
        // Even with no imported regions, a non-concrete higher-ranked hint
        // carries caller-frame wrappers (`ShapeWithCallerChild` /
        // `CallerArgument`) for open holes. Clone its deferred structure into
        // the closure body's frame so resuming a settled hole does not lift
        // body-frame binders past the closure's own binder.
        if imported == 0 && (term.concrete().is_some() || binders == 0) {
            return Ok(hint);
        }
        let map = |region, nesting| match region {
            Region::Bound { depth, index } if depth == nesting && index < binders => {
                Region::Bound {
                    depth,
                    index: index + imported,
                }
            }
            Region::Bound { depth, index } if depth == nesting + 1 && index < self.lexical => {
                Region::Bound {
                    depth: nesting,
                    index,
                }
            }
            other => self.import_pending(other, nesting),
        };
        if let Some(signature) = term.concrete() {
            let types = &mut body.checker.typed.types;
            let mapped = body.scratch.substitutions.map_signature(
                types,
                types.get(signature),
                binders + imported,
                &map,
                SignatureOrder::Inputs,
            );
            Ok(Some(mapped.into()))
        } else {
            // An unresolved result leaves the signature in inference
            // storage. Its own binders still follow the enclosing slots.
            let (mapped, _) = body.map_deferred_closure_signature(
                source,
                term,
                binders + imported,
                &|region, nesting| Some(map(region, nesting)),
            )?;
            Ok(Some(mapped))
        }
    }

    fn import_pending(&self, region: Region, depth: u32) -> Region {
        if let Region::Pending(_) = region
            && let Some(&index) = self
                .pending
                .as_ref()
                .and_then(|pending| pending.get(&region))
        {
            return Region::Bound { depth, index };
        }
        region
    }

    pub(super) fn infer_result(
        &self,
        body: &mut Body<'_, '_>,
        source: Site,
        term: Term,
        receivers: Option<&HashMap<NonZeroU32, Option<NonZeroU32>>>,
    ) -> (Term, Option<Term>, Vec<(u32, Region)>) {
        let (term, shape) = body.shape(term);
        let Some(ty) = term.concrete() else {
            // An open result can acquire lexical or contextual lifetimes
            // in the child, which numbers its regions afresh: a borrow it
            // stored in the caller's type hole would name an unrelated
            // caller region or none at all. Constrain the caller with the
            // exported result instead, so a body-local region never fills
            // the caller's type hole.
            let hole = body.scratch.terms.variable_class(term) == Some(Class::Any);
            let lexical_result = (self.lexical != 0 || self.consuming)
                && body.checker.for_lowir
                && body.checker.graph.has_source_sysroot();
            if shape.is_none() && (hole || lexical_result || !self.origins.is_empty()) {
                return (
                    body.scratch.terms.variable(Class::Any),
                    Some(term),
                    Vec::new(),
                );
            }
            if let Some(Shape::Aggregate(def, nominal, List::EMPTY, arguments)) = shape
                && let Some(local) = body.isolate_nominal_result(def, nominal, arguments)
            {
                return (local, Some(term), Vec::new());
            }
            return (term, None, Vec::new());
        };
        if self.origins.is_empty() || !body.checker.typed.types.has_regions(ty) {
            return (term, None, Vec::new());
        }
        let mut slots: Vec<_> = body
            .scratch
            .region_types
            .summary(&body.checker.typed, ty)
            .free
            .iter()
            .copied()
            .filter_map(|region| match region {
                Region::Bound { depth: 0, index }
                    if (self.lexical..self.imported()).contains(&index) =>
                {
                    Some(index)
                }
                _ => None,
            })
            .map(|index| (index, Region::Static))
            .collect();
        if slots.is_empty() {
            return (term, None, slots);
        }
        // The enclosing call will prove its result bound after inference.
        // Inside the closure, prove the result against its actual sources.
        for (_, region) in &mut slots {
            *region = body.region_var(source, RegionOrigin::ClosureResult);
        }
        slots.sort_unstable_by_key(|&(index, _)| index);
        body.scratch.substitutions.reset();
        let output = body.scratch.substitutions.rewrite(
            &mut body.checker.typed.types,
            ty,
            0,
            &|region, nesting| match region {
                Region::Bound { depth, index } if depth == nesting => slots
                    .binary_search_by_key(&index, |&(index, _)| index)
                    .map_or(region, |slot| slots[slot].1),
                _ => region,
            },
        );
        // A covariant receiver already chose fresh input slots and has a
        // coercion from its original type. Let its callback use those slots
        // without equating them to the callback's captures. Other result
        // regions remain available for ordinary callback inference.
        slots.retain(|&(index, _)| matches!(self.origins[(index - self.lexical) as usize],
            Region::Pending(id) if receivers.is_some_and(|receivers| receivers.get(&id) == Some(&None))));
        slots.sort_unstable_by_key(|&(_, region)| {
            let Region::Pending(id) = region else {
                unreachable!()
            };
            id
        });
        (output.into(), None, slots)
    }

    pub(super) fn export(
        &self,
        body: &mut Body<'_, '_>,
        signature: TypeId,
        captures: &CapturedRegions,
        caller_slots: &[(u32, Region)],
    ) -> FactResult<TypeId> {
        let public_end = captures.public_end();
        if self.imported() == 0 && !captures.has_imports() && caller_slots.is_empty() {
            return Ok(signature);
        }
        let types = &mut body.checker.typed.types;
        let shape = types.get(signature);
        let Shape::Function { binders, .. } = shape else {
            unreachable!()
        };
        let capture_end = captures.end();
        let public_slots = public_end - self.imported();
        Ok(body.scratch.substitutions.map_signature(
            types,
            shape,
            public_slots + (binders - capture_end) - output_index(caller_slots.len())?,
            &|region, depth| match region {
                Region::Bound {
                    depth: region_depth,
                    index,
                } if region_depth == depth && index >= capture_end => {
                    match caller_slots.binary_search_by_key(&index, |&(slot, _)| slot) {
                        Ok(slot) => shift(caller_slots[slot].1, depth),
                        Err(before) => Region::Bound {
                            depth,
                            index: public_slots + (index - capture_end)
                                - crate::arena_index::offset(before),
                        },
                    }
                }
                _ => self.export_region(region, depth, captures),
            },
            SignatureOrder::Inputs,
        ))
    }

    pub(super) fn export_deferred(
        &self,
        body: &mut Body<'_, '_>,
        (id, source): (ClosureId, Site),
        signature: Term,
        (captures, inputs): (&CapturedRegions, &DeferredInputs),
    ) -> Result<(Term, Vec<Term>)> {
        let map = |region, depth| {
            if let Some(&public) = inputs.slots.get(&region) {
                Some(shift(public, depth))
            } else if matches!(region, Region::Pending(_))
                || matches!(region, Region::Bound { depth: found, .. } if found > depth)
            {
                None
            } else {
                Some(self.export_region(region, depth, captures))
            }
        };
        body.map_deferred_closure_signature_for(Some(id), source, signature, inputs.binders, &map)
    }
}

impl Body<'_, '_> {
    pub(super) fn closure_result_uses_caller_scope(
        &mut self,
        signature: Term,
        open: &[Term],
        hint: Option<Term>,
        scope: &Scope,
    ) -> bool {
        if scope.lexical() == 0 && self.universal_slots == 0 && self.closure_lexical.is_none() {
            return false;
        }
        if open.is_empty() {
            return false;
        }
        let Some(Shape::Function {
            binders: 0,
            parameters,
            result,
            ..
        }) = self.shape(signature).1
        else {
            return false;
        };
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let signature = terms.find_root(signature);
        if hint.is_none() {
            let len = terms.list_len(types, signature, parameters);
            let pure_inputs = (0..len).all(|index| {
                terms
                    .find_root(terms.list_child(types, signature, parameters, index))
                    .concrete()
                    .is_some_and(|ty| !types.has_regions(ty))
            });
            if !pure_inputs {
                return false;
            }
        }
        super::settled::result_uses_caller_holes(types, terms, result, hint, open)
    }

    // Preserve the expected constructor without letting its open type
    // arguments acquire lifetimes from the child inference unit. A result
    // with a known lifetime still needs the original contextual checking.
    fn isolate_nominal_result(
        &mut self,
        def: DefId,
        nominal: u32,
        arguments: List,
    ) -> Option<Term> {
        use declarations::generics::Argument;

        let types = &self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let args = terms.deferred_arguments(arguments);
        if let [Argument::Type(ty)] = *args {
            let ty = terms.find_root(ty);
            if terms.variable_class(ty) != Some(Class::Any) {
                return None;
            }
            let local = terms.variable(Class::Any);
            return Some(terms.defer_nominal(def, nominal, List::EMPTY, &[Argument::Type(local)]));
        }
        let mut open = false;
        for &arg in args {
            let Argument::Type(ty) = arg else { continue };
            let ty = terms.find_root(ty);
            if let Some(ty) = ty.concrete() {
                if types.has_regions(ty) {
                    return None;
                }
            } else {
                open |= matches!(terms.variable_class(ty)?, Class::Any);
            }
        }
        if !open {
            return None;
        }
        let mut args = args.to_vec();
        let mut locals = HashMap::default();
        for arg in &mut args {
            if let Argument::Type(ty) = arg {
                let root = terms.find_root(*ty);
                if terms.variable_class(root) == Some(Class::Any) {
                    *ty = *locals
                        .entry(root)
                        .or_insert_with(|| terms.variable(Class::Any));
                }
            }
        }
        Some(terms.defer_nominal(def, nominal, List::EMPTY, &args))
    }

    /// A contextual input and the result can be the same caller hole, as a
    /// fold's accumulator is. When the result named a body lifetime by the
    /// slot it borrows from, the input's occurrence is that slot too.
    pub(super) fn equate_anchored_output(
        &mut self,
        source: Site,
        (output, anchored): (Term, Term),
        inputs: &[Term],
    ) -> Result<()> {
        let (Some(before), Some(after)) = (
            self.known_type(source, output)?,
            self.known_type(source, anchored)?,
        ) else {
            return Ok(());
        };
        if before == after || !self.checker.typed.types.has_regions(before) {
            return Ok(());
        }
        let mut input_regions = HashSet::default();
        for &input in inputs {
            if let Some(ty) = self.known_type(source, input)? {
                input_regions.extend(
                    self.scratch
                        .region_types
                        .summary(&self.checker.typed, ty)
                        .free
                        .iter()
                        .copied()
                        .filter(|region| matches!(region, Region::Pending(_))),
                );
            }
        }
        if input_regions.is_empty()
            || self
                .scratch
                .terms
                .relate(
                    &self.checker.typed.types,
                    before.into(),
                    after.into(),
                    Relation::Equal,
                    false,
                )
                .is_err()
        {
            return Ok(());
        }
        let pairs = std::mem::take(&mut self.scratch.terms.region_pairs);
        for (left, right) in pairs {
            let (local, slot) = match (left, right) {
                (Region::Pending(_), Region::Bound { depth: 0, .. }) => (left, right),
                (Region::Bound { depth: 0, .. }, Region::Pending(_)) => (right, left),
                _ => continue,
            };
            if input_regions.contains(&local) {
                self.checker.typed.regions.push(RegionFact::equality(
                    self.regions.root,
                    source,
                    local,
                    slot,
                ));
            }
        }
        Ok(())
    }

    pub(super) fn known_type(&mut self, source: Site, term: Term) -> Result<Option<TypeId>> {
        self.scratch
            .terms
            .finish_known(&mut self.checker.typed.types, term)
            .map_err(|failure| self.checker.error(source, failure.message()))
    }

    /// Name a body lifetime that a contextual hole received by the capture
    /// or enclosing slot it equals, in the signature and in the hole. A
    /// fold's accumulator, for one, holds a reborrow of a captured slice.
    pub(super) fn anchor_context_regions(
        &mut self,
        signature: TypeId,
        holes: &[Term],
        first_fact: usize,
        captures: &CapturedRegions,
    ) -> TypeId {
        let typed = &self.checker.typed;
        if holes.is_empty() || !typed.types.has_regions(signature) {
            return signature;
        }
        let shape = typed.types.get(signature);
        let Shape::Function { binders, .. } = shape else {
            return signature;
        };
        let walk = &mut self.scratch.region_types;
        if !walk
            .summary(typed, signature)
            .free
            .iter()
            .any(|region| matches!(region, Region::Pending(_)))
        {
            return signature;
        }
        let mut anchors = storage_anchors(
            typed,
            self.regions.root,
            binders,
            &typed.regions[first_fact..],
        );
        // A shared borrow of a captured outer place has a caller-visible
        // witness, even if the callback's result contains no borrow.
        if let Some(uses) = self.scratch.capture_uses.as_mut()
            && !uses.moving
            && uses.borrows.is_some()
        {
            for &region in &walk.summary(typed, signature).free {
                if let Some(&path) = uses
                    .borrows
                    .as_ref()
                    .and_then(|borrows| borrows.origins.get(&region))
                    && uses.shared_capture(path)
                    && let std::collections::hash_map::Entry::Vacant(anchor) = anchors.entry(region)
                    && let Some(borrows) = uses.borrows.as_mut()
                    && let Region::Bound { index, .. } = *borrows
                        .anchors
                        .entry(path)
                        .or_insert_with(|| captures.reserve_borrow())
                {
                    anchor.insert(index);
                }
            }
        }
        if anchors.is_empty() {
            return signature;
        }
        let binders = binders.max(captures.end());
        self.universal_slots = self.universal_slots.max(binders);
        let anchor = |region: Region, depth| match region {
            Region::Pending(_) => anchors
                .get(&region)
                .map_or(region, |&index| Region::Bound { depth, index }),
            _ => region,
        };
        self.anchor_holes(holes, &anchor);
        self.scratch.substitutions.reset();
        self.scratch.substitutions.map_signature(
            &mut self.checker.typed.types,
            shape,
            binders,
            &anchor,
            SignatureOrder::Inputs,
        )
    }

    /// Rewrite the settled holes of a contextual signature with `anchor`.
    fn anchor_holes(&mut self, holes: &[Term], anchor: &impl Fn(Region, u32) -> Region) {
        for &hole in holes {
            let Some(ty) = self.scratch.terms.root(hole).concrete() else {
                continue;
            };
            if !self.checker.typed.types.has_regions(ty) {
                continue;
            }
            self.scratch.substitutions.reset();
            let anchored =
                self.scratch
                    .substitutions
                    .rewrite(&mut self.checker.typed.types, ty, 0, anchor);
            if anchored != ty {
                let _ = self.scratch.terms.translate_hole(hole, anchored);
            }
        }
    }

    /// Bind the lifetimes that the body settled into open input holes of its
    /// contextual signature. `Option<&mut [u8]>::map` names its callback's
    /// input, but in `buf.try_into().map(|buf| put(buf))` the input is the
    /// caller's inference variable until the body settles it. As in rustc,
    /// such an input's lifetime belongs to the caller: each lifetime this
    /// body introduced in an input becomes a slot that the caller reads as
    /// a fresh lifetime of its own, in the public signature and the hole.
    /// A borrow the body makes, or a lifetime from elsewhere, has no caller
    /// name and stays unresolved.
    pub(super) fn bind_settled_hole_inputs(
        &mut self,
        signature: TypeId,
        source: Site,
        holes: &[Term],
        first_fact: usize,
    ) -> (TypeId, Vec<u32>) {
        let typed = &self.checker.typed;
        if holes.is_empty() || !typed.types.has_regions(signature) {
            return (signature, Vec::new());
        }
        let shape = typed.types.get(signature);
        let Shape::Function {
            binders,
            parameters,
            result,
            ..
        } = shape
        else {
            return (signature, Vec::new());
        };
        let walk = &mut self.scratch.region_types;
        let mut pending = Vec::new();
        for &input in typed.types.lists.get(parameters) {
            let free = &walk.summary(typed, input).free;
            pending.extend(
                free.iter()
                    .copied()
                    .filter(|region| matches!(region, Region::Pending(_))),
            );
        }
        if pending.is_empty() {
            return (signature, Vec::new());
        }
        let root = self.regions.root;
        let mut slots: Vec<(Region, u32)> = Vec::new();
        let mut next = binders;
        for fact in &typed.regions[first_fact..] {
            if let RegionFact::Variable {
                body,
                region,
                origin,
                ..
            } = *fact
                && body == root
                && !matches!(
                    origin,
                    RegionOrigin::ExpressionBorrow | RegionOrigin::PatternBorrow
                )
                && pending.contains(&region)
                && slots.iter().all(|&(bound, _)| bound != region)
            {
                slots.push((region, next));
                next += 1;
            }
        }
        if slots.is_empty() {
            return (signature, Vec::new());
        }
        // A helper can reborrow an input before it becomes a field of
        // the result. Keep a distinct caller slot for that reborrow so
        // the body exports the outlives edge along with the signature.
        let mut flow = None;
        for &target in &walk.summary(typed, result).free {
            if !matches!(target, Region::Pending(_)) || pending.contains(&target) {
                continue;
            }
            let flow = flow.get_or_insert_with(|| {
                let mut flow = OutputSources::new(
                    typed,
                    (root, binders),
                    &typed.regions[first_fact..],
                    &[],
                    false,
                );
                flow.index();
                flow
            });
            let mut supplied = false;
            if flow.visit(target, |origin| {
                supplied |= slots.iter().any(|&(input, _)| input == origin);
            }) && supplied
            {
                slots.push((target, next));
                next += 1;
            }
        }
        for &(region, index) in &slots {
            self.checker.typed.regions.push(RegionFact::equality(
                root,
                source,
                region,
                Region::Bound { depth: 0, index },
            ));
        }
        let anchor = |region: Region, depth| {
            slots
                .iter()
                .find(|&&(bound, _)| bound == region)
                .map_or(region, |&(_, index)| Region::Bound { depth, index })
        };
        self.anchor_holes(holes, &anchor);
        self.scratch.substitutions.reset();
        let signature = self.scratch.substitutions.map_signature(
            &mut self.checker.typed.types,
            shape,
            next,
            &anchor,
            SignatureOrder::Inputs,
        );
        (signature, (binders..next).collect())
    }

    /// Show the caller the holes of its contextual signature that the body
    /// settled. The body reads enclosing, imported and captured lifetimes
    /// as its own slots; the caller reads the lifetimes they stand for, as
    /// the exported signature does. A hole that names one of the closure's
    /// own binders or a lifetime of the body stays as the body left it.
    pub(super) fn translate_context_holes(
        &mut self,
        holes: &[Term],
        (scope, captures, slots): (&Scope, &CapturedRegions, &[(u32, Region)]),
        exported: Option<&DeferredInputs>,
        deferred: Option<&mut super::Deferred>,
    ) {
        let mut original = Vec::new();
        let caller = |region, nesting| {
            scope
                .caller_region(region, nesting, captures, slots)
                .or_else(|| {
                    exported
                        .and_then(|inputs| inputs.slots.get(&region).copied())
                        .filter(|mapped| !matches!(mapped, Region::Bound { .. }))
                        .map(|mapped| shift(mapped, nesting))
                })
        };
        let mut translations = Vec::new();
        for &hole in holes {
            // A settled term links to its canonical type. An open one is
            // reached again through its settled parts.
            let Some(ty) = self.scratch.terms.root(hole).concrete() else {
                continue;
            };
            let typed = &self.checker.typed;
            if !typed.types.has_regions(ty) {
                continue;
            }
            let walk = &mut self.scratch.region_types;
            let unnamed = walk
                .summary(typed, ty)
                .free
                .iter()
                .any(|&region| caller(region, 0).is_none());
            if unnamed || walk.exhausted {
                continue;
            }
            self.scratch.substitutions.reset();
            let translated = self.scratch.substitutions.rewrite(
                &mut self.checker.typed.types,
                ty,
                0,
                &|region, nesting| caller(region, nesting).unwrap_or(region),
            );
            // Even an identity mapping can change again as the enclosing
            // body exports its own captures.
            if deferred.is_some() && (translated != ty || self.closure_lexical.is_some()) {
                original.push((hole, ty));
            }
            if translated != ty {
                translations.push((hole, translated));
            }
        }
        if let Some(deferred) = deferred {
            deferred.body_holes = original.into_boxed_slice();
        }
        // Read every hole before relinking any, so a hole that reaches
        // another through its link is not translated twice.
        for (hole, translated) in translations {
            let _ = self.scratch.terms.translate_hole(hole, translated);
        }
    }

    pub(super) fn relate_exported_closure_output(
        &mut self,
        source: Site,
        signature: Term,
        expected: Option<Term>,
    ) -> Result<Term> {
        let Some(expected) = expected else {
            return Ok(signature);
        };
        let (
            _,
            Some(Shape::Function {
                binders, result, ..
            }),
        ) = self.shape(signature)
        else {
            unreachable!()
        };
        let bound = self.signature_regions(result, |region| matches!(region, Region::Bound { .. }));
        if bound
            .iter()
            .any(|&region| matches!(region, Region::Bound { depth: 0, index } if index < binders))
        {
            if self.relate_quantified_closure_output(source, binders, result, expected)? {
                return Ok(signature);
            }
            return Err(self.checker.error(source, OUTLIVES));
        }
        // A returned closure can name an enclosing lifetime only in
        // its signature. The storage walk above sees its environment.
        let result = if matches!(self.shape(result).1, Some(Shape::Closure(..)))
            || bound
                .iter()
                .any(|&region| matches!(region, Region::Bound { depth: 1.., .. }))
        {
            self.shift_exported_closure_result(source, binders, result)?
        } else {
            result
        };
        let (expected_root, expected_shape) = self.shape(expected);
        if binders == 0
            && self.checker.for_lowir
            && self.checker.flow.regions
            && expected_shape.is_none()
            && !self.scratch.terms.is_captured_input(expected_root)
            && !self.scratch.terms.is_enclosing_frame_term(expected_root)
            && match self.shape(result).1 {
                Some(Shape::Reference(false, region, _)) if region != Region::Erased => true,
                Some(shape @ Shape::Aggregate(..)) => {
                    self.nominal_output_can_shorten(result, shape)
                }
                Some(shape @ Shape::Tuple(fields)) => {
                    self.joins_tuple_storage(result, Some(shape))
                        && (self.shared_callback_output(expected)
                            || self.tuple_has_shared_reference(result, fields))
                }
                Some(Shape::Reference(true, ..)) => self.shared_callback_output(expected),
                _ => false,
            }
        {
            // A closure's return expression is a coercion site: covariant
            // regions in an inferred shared reference, tuple, or shortenable
            // nominal can shorten to the caller's target type while `SameShape`
            // keeps invariant and contravariant positions exact.
            let (actual, shape) = self.shape(result);
            let view = if let Some(mut reference) = super::super::Reference::from_shape(shape) {
                if let Some(ty) = actual.concrete()
                    && self.checker.typed.types.has_regions(ty)
                {
                    let fresh = self.fresh_operand_regions(source, ty)?;
                    (fresh != ty).then_some(fresh.into())
                } else {
                    if let Some(referent) =
                        self.scratch.terms.find_root(reference.referent).concrete()
                        && self.checker.typed.types.has_regions(referent)
                    {
                        reference.referent = self.fresh_operand_regions(source, referent)?.into();
                    }
                    Some(self.fresh_reference_join(source, reference))
                }
            } else if matches!(shape, Some(Shape::Aggregate(..))) {
                match self.fresh_nominal_local(source, actual)? {
                    Some(view) => Some(view),
                    None => actual
                        .concrete()
                        .filter(|&ty| self.checker.typed.types.has_regions(ty))
                        .map(|ty| self.fresh_operand_regions(source, ty))
                        .transpose()?
                        .filter(|&fresh| Term::from(fresh) != actual)
                        .map(|fresh| {
                            self.require_predicate(source, Predicate::WellFormed(fresh));
                            fresh.into()
                        }),
                }
            } else if self.joins_tuple_storage(actual, shape) {
                self.fresh_tuple_storage(source, actual)?
            } else {
                None
            };
            let mut diagnostic = source;
            if let Some(Shape::Reference(false, region, _)) = shape
                && region != Region::Static
                && !self.shared_callback_output(expected)
                && let Some((callee, _)) = self.aggregate_callable_context
            {
                diagnostic = callee;
            }
            if let Some(view) = view {
                self.scratch.region_coercions.push((
                    diagnostic,
                    result,
                    view,
                    super::RegionCoercion::SameShape,
                ));
                self.unify(view, expected, source)?;
                let bound =
                    self.signature_regions(view, |region| matches!(region, Region::Bound { .. }));
                let signature_view = if matches!(self.shape(view).1, Some(Shape::Closure(..)))
                    || !bound.is_empty()
                {
                    // Lift caller-frame lifetimes back under the callable's binder.
                    self.scratch.substitutions.reset();
                    self.map_closure_component(
                        source,
                        view,
                        0,
                        &|region, nesting| {
                            Some(match region {
                                Region::Bound { depth, index } if depth >= nesting => {
                                    Region::Bound {
                                        depth: depth + 1,
                                        index,
                                    }
                                }
                                _ => region,
                            })
                        },
                        &mut ComponentMap::default(),
                    )?
                } else {
                    view
                };
                return Ok(self.replace_call_result(signature, signature_view));
            }
        }
        self.unify(result, expected, source)?;
        Ok(signature)
    }

    fn shift_exported_closure_result(
        &mut self,
        source: Site,
        binders: u32,
        result: Term,
    ) -> Result<Term> {
        // Relate a type in the caller, outside the callable binder.
        self.scratch.substitutions.reset();
        self.map_closure_component(
            source,
            result,
            0,
            &|region, nesting| {
                if matches!(region, Region::Bound { depth, index } if depth == nesting && index < binders)
                {
                    return None;
                }
                Some(match region {
                    Region::Bound { depth, index } if depth > nesting => Region::Bound {
                        depth: depth - 1,
                        index,
                    },
                    _ => region,
                })
            },
            &mut ComponentMap::default(),
        )
    }

    // When a higher-ranked callback's expected result still holds a deferred
    // projection under the callback's own binder (such as
    // `for<'de> FnOnce(&'de _) -> Result<<?Y as Yokeable<'de>>::Output, ?E>`),
    // leave those non-generic projection placeholders for later projection and
    // callable proofs while still relating sibling non-capturing arguments and
    // rejecting escapes into outer generic parameters.
    fn relate_quantified_closure_output(
        &mut self,
        source: Site,
        binders: u32,
        result: Term,
        expected: Term,
    ) -> Result<bool> {
        let callback_context = self.callback_kind.is_some_and(|(site, _)| site == source)
            || self.aggregate_callable_context.is_some();
        if !callback_context
            || self
                .scratch
                .local_projections
                .pending
                .as_deref()
                .is_none_or(|work| work.request_count() == 0)
        {
            return Ok(false);
        }
        self.relate_quantified_output_component(source, binders, result, expected, 16)
    }

    fn relate_quantified_output_component(
        &mut self,
        source: Site,
        binders: u32,
        actual: Term,
        expected: Term,
        depth: u8,
    ) -> Result<bool> {
        let (actual, actual_shape) = self.shape(actual);
        let (expected, expected_shape) = self.shape(expected);
        let bound = self.signature_regions(actual, |region| matches!(region, Region::Bound { .. }));
        let captures_binder = bound
            .iter()
            .any(|&region| matches!(region, Region::Bound { depth: 0, index } if index < binders));
        if !captures_binder {
            let shifted = if matches!(actual_shape, Some(Shape::Closure(..)))
                || bound
                    .iter()
                    .any(|&region| matches!(region, Region::Bound { depth: 1.., .. }))
            {
                self.shift_exported_closure_result(source, binders, actual)?
            } else {
                actual
            };
            self.unify(shifted, expected, source)?;
            return Ok(true);
        }
        if expected_shape.is_none() {
            return Ok(!self.scratch.terms.is_generic_argument(expected));
        }
        let Some(next_depth) = depth.checked_sub(1) else {
            return Ok(false);
        };
        match (actual_shape, expected_shape) {
            (
                Some(Shape::Aggregate(a_def, _, List::EMPTY, a_args)),
                Some(Shape::Aggregate(e_def, _, List::EMPTY, e_args)),
            ) if a_def == e_def => self.relate_quantified_aggregate_output(
                source,
                binders,
                (actual, a_args),
                (expected, e_args),
                next_depth,
            ),
            (Some(Shape::Tuple(a_fields)), Some(Shape::Tuple(e_fields))) => {
                let types = &self.checker.typed.types;
                let terms = &self.scratch.terms;
                let count = terms.list_len(types, actual, a_fields);
                if count != terms.list_len(types, expected, e_fields) {
                    return Ok(false);
                }
                let pairs: Vec<_> = (0..count)
                    .map(|index| {
                        (
                            terms.list_child(types, actual, a_fields, index),
                            terms.list_child(types, expected, e_fields, index),
                        )
                    })
                    .collect();
                for (a_ty, e_ty) in pairs {
                    if !self.relate_quantified_output_component(
                        source, binders, a_ty, e_ty, next_depth,
                    )? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn relate_quantified_aggregate_output(
        &mut self,
        source: Site,
        binders: u32,
        (actual, a_args): (Term, List),
        (expected, e_args): (Term, List),
        depth: u8,
    ) -> Result<bool> {
        use declarations::generics::Argument;

        let types = &self.checker.typed.types;
        let actual_args = self
            .scratch
            .terms
            .item_arguments(types, actual, a_args)
            .to_vec();
        let expected_args = self
            .scratch
            .terms
            .item_arguments(types, expected, e_args)
            .to_vec();
        if actual_args.len() != expected_args.len() {
            return Ok(false);
        }
        for (a_arg, e_arg) in actual_args.into_iter().zip(expected_args) {
            match (a_arg, e_arg) {
                (Argument::Type(a_ty), Argument::Type(e_ty)) => {
                    if !self
                        .relate_quantified_output_component(source, binders, a_ty, e_ty, depth)?
                    {
                        return Ok(false);
                    }
                }
                (Argument::Const(a_const), Argument::Const(e_const)) => {
                    self.scratch
                        .terms
                        .unify_consts(a_const, e_const)
                        .map_err(|failure| self.checker.error(source, failure.message()))?;
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    fn nominal_output_can_shorten(&self, term: Term, shape: Shape<Term>) -> bool {
        matches!(shape, Shape::Aggregate(..)) && self.type_has_covariant_static(term, 8)
    }

    fn type_has_covariant_static(&self, term: Term, depth: u8) -> bool {
        use declarations::generics::Argument;
        if depth == 0 {
            return false;
        }
        let crate_data = &self.checker.typed;
        let types = &crate_data.types;
        let terms = &self.scratch.terms;
        let root = terms.find_root(term);
        match terms.shape(types, root) {
            Some(Shape::Reference(mutable, region, referent)) => {
                region == Region::Static
                    || !mutable && self.type_has_covariant_static(referent, depth - 1)
            }
            Some(
                Shape::Pointer(false, inner)
                | Shape::Slice(inner)
                | Shape::Array(inner, _)
                | Shape::DependentArray(inner, _),
            ) => self.type_has_covariant_static(inner, depth - 1),
            Some(Shape::Tuple(fields)) => (0..terms.list_len(types, root, fields)).any(|index| {
                self.type_has_covariant_static(
                    terms.list_child(types, root, fields, index),
                    depth - 1,
                )
            }),
            Some(Shape::Aggregate(owner, _, regions, args)) => {
                let Some(nominal) = crate_data.contracts.nominals.get(&owner) else {
                    return false;
                };
                types
                    .region_lists
                    .get(regions)
                    .iter()
                    .enumerate()
                    .any(|(i, &region)| region == Region::Static && nominal.covariant_lifetime(i))
                    || terms
                        .item_arguments(types, root, args)
                        .iter()
                        .enumerate()
                        .any(|(i, &arg)| {
                            matches!(
                                arg,
                                Argument::Type(arg)
                                    if nominal.covariant_argument(i)
                                        && self.type_has_covariant_static(arg, depth - 1)
                            )
                        })
            }
            _ => false,
        }
    }

    fn tuple_has_shared_reference(&self, term: Term, fields: List) -> bool {
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        (0..terms.list_len(types, term, fields)).any(|index| {
            let child = terms.find_root(terms.list_child(types, term, fields, index));
            matches!(
                terms.shape(types, child),
                Some(Shape::Reference(false, region, _)) if region != Region::Erased
            )
        })
    }

    pub(in crate::names::types::body) fn map_deferred_closure_signature(
        &mut self,
        source: Site,
        signature: Term,
        binders: u32,
        map: &impl Fn(Region, u32) -> Option<Region>,
    ) -> Result<(Term, Vec<Term>)> {
        self.map_deferred_closure_signature_for(None, source, signature, binders, map)
    }

    fn map_deferred_closure_signature_for(
        &mut self,
        exporting: Option<ClosureId>,
        source: Site,
        signature: Term,
        binders: u32,
        map: &impl Fn(Region, u32) -> Option<Region>,
    ) -> Result<(Term, Vec<Term>)> {
        let mut components = ComponentMap {
            exporting,
            ..ComponentMap::default()
        };
        self.scratch.substitutions.reset();
        let public =
            self.map_closure_function(source, signature, binders, 0, map, &mut components)?;
        Ok((public, components.open))
    }

    fn map_closure_function(
        &mut self,
        source: Site,
        signature: Term,
        binders: u32,
        depth: u32,
        map: &impl Fn(Region, u32) -> Option<Region>,
        components: &mut ComponentMap,
    ) -> Result<Term> {
        let (signature, shape) = self.shape(signature);
        let Some(Shape::Function {
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
            ..
        }) = shape
        else {
            unreachable!();
        };
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let mut parameters: Vec<_> = (0..terms.list_len(types, signature, parameters))
            .map(|index| terms.list_child(types, signature, parameters, index))
            .collect();
        for input in &mut parameters {
            *input = self.map_closure_component(source, *input, depth, map, components)?;
        }
        let result = self.map_closure_component(source, result, depth, map, components)?;
        Ok(self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Function {
                binders,
                parameters: List::EMPTY,
                result,
                unsafe_,
                abi,
                variadic,
            },
            &parameters,
        ))
    }

    pub(super) fn rewrite_output_signature(
        &mut self,
        output: Term,
        replacements: &HashMap<Region, Region>,
    ) -> Result<Term> {
        self.map_closure_component(
            self.regions.root,
            output,
            0,
            &|region, depth| {
                Some(
                    replacements
                        .get(&region)
                        .map_or(region, |&bound| shift(bound, depth)),
                )
            },
            &mut ComponentMap::default(),
        )
    }

    fn map_closure_component(
        &mut self,
        source: Site,
        term: Term,
        depth: u32,
        map: &impl Fn(Region, u32) -> Option<Region>,
        components: &mut ComponentMap,
    ) -> Result<Term> {
        let (term, shape) = self.shape(term);
        if let Some(&ty) = components.mapped.get(&(term, depth)) {
            return Ok(ty);
        }
        let known = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, term)
            .map_err(|failure| self.checker.error(source, failure.message()))?;
        let unresolved = || {
            self.checker
                .error(source, "closure signature has an unresolved lifetime")
        };
        if let Some(known) = known {
            if !components.allow_unresolved
                && self
                    .scratch
                    .region_types
                    .any_free_region(&self.checker.typed, known, |region| {
                        map(region, depth).is_none()
                    })
            {
                return Err(unresolved());
            }
            let ty = self.scratch.substitutions.rewrite(
                &mut self.checker.typed.types,
                known,
                depth,
                &|region, depth| map(region, depth).unwrap_or(region),
            );
            components.mapped.insert((term, depth), ty.into());
            return Ok(ty.into());
        }
        let allow_unresolved = components.allow_unresolved;
        let map_region = |region, depth| {
            if allow_unresolved {
                Ok(map(region, depth).unwrap_or(region))
            } else {
                map(region, depth).ok_or_else(unresolved)
            }
        };
        let (shape, children) = match shape {
            Some(Shape::Reference(mutable, region, child)) => {
                let region = map_region(region, depth)?;
                let child = self.map_closure_component(source, child, depth, map, components)?;
                (Shape::Reference(mutable, region, child), Vec::new())
            }
            Some(Shape::Tuple(list)) => {
                let types = &self.checker.typed.types;
                let terms = &self.scratch.terms;
                let mut fields: Vec<_> = (0..terms.list_len(types, term, list))
                    .map(|index| terms.list_child(types, term, list, index))
                    .collect();
                for field in &mut fields {
                    *field = self.map_closure_component(source, *field, depth, map, components)?;
                }
                (Shape::Tuple(List::EMPTY), fields)
            }
            Some(Shape::Array(child, length)) => {
                let child = self.map_closure_component(source, child, depth, map, components)?;
                (Shape::Array(child, length), Vec::new())
            }
            Some(Shape::DependentArray(child, length)) => {
                let child = self.map_closure_component(source, child, depth, map, components)?;
                (Shape::DependentArray(child, length), Vec::new())
            }
            Some(Shape::Closure(id, signature, arguments, storage)) => {
                // The environment belongs to the enclosing result. Enter
                // one more binder for the returned callable's signature,
                // including when its result still has an inference hole.
                let env = self.map_closure_component(source, storage, depth, map, components)?;
                let nested = match self.shape(signature).1 {
                    Some(Shape::Function { binders, .. })
                        if !allow_unresolved
                            && components.exporting.is_some_and(|exporting| {
                                id.0 < exporting.0 || id.0 & ClosureId::IMPORTED != 0
                            }) =>
                    {
                        // A closure formed before the closure being exported
                        // carries its creator's signature regions, matching the
                        // concrete walk (`RegionUse::General`), which checks
                        // only its environment while rewriting known regions.
                        let mut nested_components = ComponentMap {
                            exporting: components.exporting,
                            allow_unresolved: true,
                            ..ComponentMap::default()
                        };
                        self.map_closure_function(
                            source,
                            signature,
                            binders,
                            depth + 1,
                            map,
                            &mut nested_components,
                        )?
                    }
                    Some(Shape::Function { binders, .. }) => self.map_closure_function(
                        source,
                        signature,
                        binders,
                        depth + 1,
                        map,
                        components,
                    )?,
                    _ => signature,
                };
                let ty = if storage == env && nested == signature {
                    term
                } else {
                    self.scratch
                        .terms
                        .defer_structure(Shape::Closure(id, nested, arguments, env), &[])
                };
                components.mapped.insert((term, depth), ty);
                return Ok(ty);
            }
            Some(
                result @ (Shape::Aggregate(_, _, regions, arguments)
                | Shape::Opaque(_, _, regions, arguments)),
            ) => {
                use declarations::generics::Argument;
                let mut regions = self.checker.typed.types.region_lists.get(regions).to_vec();
                for region in &mut regions {
                    *region = map_region(*region, depth)?;
                }
                let mut arguments = self.scratch.terms.deferred_arguments(arguments).to_vec();
                for argument in &mut arguments {
                    if let Argument::Type(ty) = argument {
                        *ty = self.map_closure_component(source, *ty, depth, map, components)?;
                    }
                }
                let regions = self.checker.typed.types.region_lists.intern(&regions);
                let ty = self.rescope_closure_application(result, regions, &arguments);
                components.mapped.insert((term, depth), ty);
                return Ok(ty);
            }
            _ => {
                // Shared holes can settle in the caller. Any region
                // introduced then needs independent source evidence.
                components.open.push(term);
                components.mapped.insert((term, depth), term);
                return Ok(term);
            }
        };
        let ty = self
            .scratch
            .terms
            .structure(&mut self.checker.typed.types, shape, &children);
        components.mapped.insert((term, depth), ty);
        Ok(ty)
    }
}

#[derive(Default)]
struct ComponentMap {
    open: Vec<Term>,
    mapped: HashMap<(Term, u32), Term>,
    exporting: Option<ClosureId>,
    allow_unresolved: bool,
}

impl Scope {
    pub(super) fn has_capture_origin(&self, region: Region, captures: &CapturedRegions) -> bool {
        match region {
            Region::Static | Region::Erased => true,
            Region::Bound { depth: 0, index } => {
                index < self.imported() || captures.source(index).is_some()
            }
            _ => false,
        }
    }

    pub(super) fn capture_origin(
        &self,
        region: Region,
        nesting: u32,
        captures: &CapturedRegions,
    ) -> Region {
        if let Region::Bound { depth, index } = region
            && depth == nesting
            && index >= self.lexical
        {
            let origin = if index < self.imported() {
                Some(self.origins[(index - self.lexical) as usize])
            } else {
                captures.source(index)
            };
            if let Some(origin) = origin {
                return shift(origin, nesting);
            }
        }
        region
    }

    /// The caller's name for a region of the body's frame at `nesting`, or
    /// `None` for a lifetime the caller cannot name.
    pub(super) fn caller_region(
        &self,
        region: Region,
        nesting: u32,
        captures: &CapturedRegions,
        slots: &[(u32, Region)],
    ) -> Option<Region> {
        match region {
            Region::Bound { depth, index } if depth == nesting => {
                if index < self.lexical {
                    Some(region)
                } else if index < self.imported() {
                    Some(shift(
                        self.origins[(index - self.lexical) as usize],
                        nesting,
                    ))
                } else if index < captures.end() {
                    captures.source(index).map(|origin| shift(origin, nesting))
                } else {
                    slots
                        .binary_search_by_key(&index, |&(slot, _)| slot)
                        .ok()
                        .map(|found| shift(slots[found].1, nesting))
                }
            }
            Region::Bound { depth, .. } if depth > nesting => None,
            Region::Pending(_) => None,
            other => Some(other),
        }
    }

    fn export_region(&self, region: Region, nesting: u32, captures: &CapturedRegions) -> Region {
        match region {
            Region::Bound { depth, index } if depth == nesting && index < self.lexical => {
                Region::Bound {
                    depth: depth + 1,
                    index,
                }
            }
            Region::Bound { depth, index } if depth == nesting && index < self.imported() => {
                self.origins[(index - self.lexical) as usize]
            }
            Region::Bound { depth, index } if depth == nesting => {
                if let Some(origin) = captures.source(index) {
                    shift(origin, nesting + 1)
                } else {
                    Region::Bound {
                        depth,
                        index: index - self.imported(),
                    }
                }
            }
            other => other,
        }
    }
}
