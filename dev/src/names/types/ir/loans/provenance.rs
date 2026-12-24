use crate::fasthash::{HashMap, HashSet};
use crate::names::types::ir::table_index;
use std::num::NonZeroU32;

use super::places::{Places, Root, Step, offset};
use super::points::Points;
use super::{
    BOX_PAYLOAD, BlockId, BorrowKind, Budget, Check, Context, Instruction, LocalId, LocalRole,
    NodeId, PathId, Place, Rvalue, Shape, TemporaryEnd, TypeId, ValueId, places,
};
use crate::names::types::store::Region;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct Location {
    pub(super) block: BlockId,
    pub(super) point: u32,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) struct ReachingDefinition {
    pub(super) local: LocalId,
    pub(super) read: Location,
    pub(super) definition: Location,
}

// The reaching definitions selected along one search path. Each selection
// after the first was read on the straight line before the definition that
// `outer` selected, so together they describe one execution path from the
// innermost definition to the access.
#[derive(Clone, Copy)]
struct Selection {
    condition: ReachingDefinition,
    outer: Option<NonZeroU32>,
}

#[derive(Clone, Copy)]
enum Definition {
    Live,
    Store(Place, ValueId),
    View(Place, bool),
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) enum Visit {
    Unknown,
    Current,
    Previous,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Candidate {
    pub(super) visit: Visit,
    pub(super) path: PathId,
    parents: u32,
    definition: Option<NonZeroU32>,
}

impl Candidate {
    pub(super) fn direct(path: PathId) -> Self {
        Self {
            path,
            visit: Visit::Unknown,
            parents: 0,
            definition: None,
        }
    }
}

#[derive(Clone, Copy)]
struct Parent {
    loan: u32,
    previous: u32,
}

struct SharedBorrow {
    value: ValueId,
    path: PathId,
    suffix: usize,
    previous: u32,
}

// A search of a pointer slot's address, pushed at `depth` on the work stack.
// Its descendants finish before anything below it, so when the stack returns
// to `depth` every candidate it found follows the first `found` candidates,
// and every path it ended at a repeated loan follows the first `repeated`.
struct SlotSearch {
    depth: usize,
    found: usize,
    repeated: usize,
    candidate: Candidate,
}

#[derive(Default)]
pub(super) struct Provenance {
    definitions: Vec<(LocalId, Location, Definition)>,
    offsets: Vec<u32>,
    values: Vec<Option<Location>>,
    sources: Vec<(u32, u32)>,
    by_root: Vec<(Root, u32)>,
    candidates: Vec<Candidate>,
    parents: Vec<Parent>,
    parent_ids: HashMap<(u32, u32), u32>,
    reaching: Vec<Selection>,
    reaching_ids: HashMap<(ReachingDefinition, Option<NonZeroU32>), NonZeroU32>,
    work: Vec<Query>,
    predecessors: Vec<Location>,
    // When all reaching writes define the whole local, a search from
    // block entry stops at the same locations for every field and loan.
    entry_writes: HashMap<(LocalId, BlockId), std::ops::Range<usize>>,
    stops: Vec<Location>,
    seen: Vec<u32>,
    epoch: u32,
    steps: Vec<Step>,
    aliases: Vec<PathId>,
    visited_values: HashSet<Query>,
    shared_borrows: Vec<SharedBorrow>,
    slot_searches: Vec<SlotSearch>,
    // The pointer's identity with each chain that an open slot search
    // followed to a repeated loan.
    repeated: Vec<Candidate>,
    argument_references: Vec<Vec<Step>>,
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct Query {
    cursor: Cursor,
    suffix: Vec<Step>,
    fields: Vec<Step>,
    fallback: PathId,
    opaque: Option<(PathId, Visit)>,
    parents: u32,
    definition: Option<NonZeroU32>,
    read_line: Option<BlockId>,
    // The straight line of the innermost selected definition, while the
    // search has followed its value without crossing a join.
    segment: Option<BlockId>,
    shared_borrow: u32,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Cursor {
    Address(PathId, Location),
    Load(PathId, Location),
    Value(ValueId),
    External,
}

impl Provenance {
    pub(super) fn build(
        &mut self,
        cx: &Context<'_>,
        points: &Points,
        places: &mut Places,
        budget: &mut Budget,
    ) -> Check<()> {
        self.index(cx, points, budget)?;
        self.candidates.clear();
        self.by_root.clear();
        self.sources.clear();
        self.sources.resize(places.loans.len(), (0, 0));
        let mut output = Vec::new();
        for id in 0..places.loans.len() {
            let loan = places.loans[id];
            let Some(location) = self.values[loan.value.index()] else {
                continue;
            };
            self.resolve(cx, points, places, loan.path, location, budget, &mut output)?;
            let start = table_index(self.candidates.len())?;
            self.candidates.extend(output.iter().copied());
            let loan_id = table_index(id)?;
            self.by_root
                .extend(output.iter().map(|c| (places[c.path].root, loan_id)));
            if let Some(path) = places.capture_path(loan_id) {
                self.by_root.push((places[path].root, loan_id));
            }
            self.sources[id] = (start, table_index(self.candidates.len())?);
        }
        self.by_root.sort_unstable();
        self.by_root.dedup();
        Ok(())
    }

    pub(super) fn index(
        &mut self,
        cx: &Context<'_>,
        points: &Points,
        budget: &mut Budget,
    ) -> Check<()> {
        self.definitions.clear();
        self.values.clear();
        self.values.resize(cx.body.values.indices().len(), None);
        self.seen.clear();
        self.seen.resize(cx.blocks().len(), 0);
        self.epoch = 0;
        self.parents.clear();
        self.parent_ids.clear();
        self.reaching.clear();
        self.reaching_ids.clear();
        self.entry_writes.clear();
        self.stops.clear();
        for &block in &points.order {
            let start = points.block(block).start;
            for (offset, statement) in cx
                .model
                .statements(&cx.blocks()[block.index()])
                .iter()
                .enumerate()
            {
                budget.charge(1)?;
                let location = Location {
                    block,
                    point: start + table_index(offset)?,
                };
                let (local, definition) = match statement.kind {
                    Instruction::Eval(id) => {
                        self.values[id.index()] = Some(location);
                        continue;
                    }
                    Instruction::Live(local) | Instruction::Dead(local) => {
                        (local, Definition::Live)
                    }
                    Instruction::Store(place, id) => {
                        let Some(Place::Local(local)) = cx.model.place_root(cx.body, place) else {
                            continue;
                        };
                        (local, Definition::Store(place, id))
                    }
                    Instruction::BindView(local, place) => {
                        let LocalRole::GuardView(view) =
                            cx.model.locals(cx.body)[local.index()].role
                        else {
                            unreachable!()
                        };
                        (
                            local,
                            Definition::View(place, cx.model.guard_views[view as usize].by_ref),
                        )
                    }
                    _ => continue,
                };
                let ty = cx.model.locals(cx.body)[local.index()].ty;
                if cx.types.has_regions(ty) {
                    self.definitions.push((local, location, definition));
                }
            }
        }
        self.definitions
            .sort_unstable_by_key(|&(local, location, _)| {
                (local.index(), location.block.index(), location.point)
            });
        self.offsets.clear();
        self.offsets.resize(cx.model.locals(cx.body).len() + 1, 0);
        for &(local, _, _) in &self.definitions {
            self.offsets[local.index() + 1] += 1;
        }
        for index in 1..self.offsets.len() {
            self.offsets[index] += self.offsets[index - 1];
        }

        Ok(())
    }

    pub(super) fn in_root(&self, root: Root) -> impl Iterator<Item = u32> + '_ {
        let start = self.by_root.partition_point(|&(other, _)| other < root);
        self.by_root[start..]
            .iter()
            .take_while(move |&&(other, _)| other == root)
            .map(|&(_, id)| id)
    }

    pub(super) fn root_loans(&self, root: Root, first: u32, last: u32) -> &[(Root, u32)] {
        let start = self.by_root.partition_point(|&entry| entry < (root, first));
        let entries = &self.by_root[start..];
        let end = entries.partition_point(|&entry| entry <= (root, last));
        &entries[..end]
    }

    pub(super) fn expired(
        &mut self,
        cx: &Context<'_>,
        points: &Points,
        value: ValueId,
        location: Location,
        budget: &mut Budget,
    ) -> Check<bool> {
        let Some(&TemporaryEnd {
            block: end_block,
            statement: end_statement,
            ..
        }) = cx.model.temporary_ends.get(&value)
        else {
            return Ok(false);
        };
        let end = points.block(end_block).start + end_statement
            - cx.blocks()[end_block.index()].statements.start;
        let Some(definition) = self.values[value.index()] else {
            return Ok(false);
        };
        if definition.block == location.block && definition.point < location.point {
            return Ok(end_block == location.block
                && definition.point < end
                && end <= location.point);
        }
        self.epoch += 1;
        let epoch = self.epoch;
        self.predecessors.clear();
        self.predecessors.push(location);
        while let Some(Location { block, point }) = self.predecessors.pop() {
            budget.charge(1)?;
            let has_definition = block == definition.block && definition.point < point;
            if block == end_block && end <= point && (!has_definition || definition.point < end) {
                return Ok(true);
            }
            if has_definition {
                continue;
            }
            for (point, block) in points.before(points.block(block).start, block) {
                if self.seen[block.index()] != epoch {
                    self.seen[block.index()] = epoch;
                    self.predecessors.push(Location { block, point });
                }
            }
        }
        Ok(false)
    }

    pub(super) fn loan(&self, id: u32) -> &[Candidate] {
        let (start, end) = self.sources[id as usize];
        &self.candidates[start as usize..end as usize]
    }

    pub(super) fn generation(&self, loan: &places::Loan) -> Option<Location> {
        self.values[loan.value.index()]
    }

    pub(super) fn value_location(&self, value: ValueId) -> Option<Location> {
        self.values[value.index()]
    }

    // A field borrowed through a call's mutable result can have an
    // opaque address. Each visit to the call produces a new value.
    pub(super) fn opaque_call(
        &self,
        cx: &Context<'_>,
        places: &Places,
        access: PathId,
        origin: PathId,
    ) -> Option<Location> {
        let path = places[access];
        let Root::Value(value) = path.root else {
            return None;
        };
        if path.shared
            || path.raw
            || !path.dereference
            || places[origin].raw
            || !places.through_root(origin, path.root)
            || !matches!(cx.value(value).kind, Rvalue::Call { .. })
        {
            return None;
        }
        self.values[value.index()]
    }

    // The candidate's selected definitions, from the innermost outward to
    // the one supplying the access.
    pub(super) fn candidate_definitions(
        &self,
        candidate: Candidate,
    ) -> impl Iterator<Item = ReachingDefinition> + '_ {
        let mut next = candidate.definition;
        std::iter::from_fn(move || {
            let selection = self.reaching[next?.get() as usize - 1];
            next = selection.outer;
            Some(selection.condition)
        })
    }

    // A definition that the access read for `candidate` when the loan's
    // `origin` read another definition of the same local on one straight
    // line: first the origin's read, then the access's, and the loan's
    // generation, with no definition of the local in between. Every pass
    // through the line runs all of it, so a loan issued on the pass that
    // the access read from saw the same value. The loan reached `origin`
    // only on an earlier pass, so it must have survived the definition.
    pub(super) fn other_definition(
        &self,
        points: &Points,
        (candidate, access): (Candidate, Location),
        (origin, generation): (Candidate, Location),
        budget: &mut Budget,
    ) -> Check<Option<Location>> {
        use std::cmp::Ordering;
        let Some(issued) = self.outermost_definition(origin, budget)? else {
            return Ok(None);
        };
        let order = |left, right| points.straight_line_order(left, right);
        if order(issued.read, generation).is_none_or(Ordering::is_gt)
            || self
                .outermost_definition(candidate, budget)?
                .is_none_or(|outer| order(outer.read, access).is_none_or(Ordering::is_gt))
        {
            return Ok(None);
        }
        let local = issued.local.index();
        let definitions =
            &self.definitions[self.offsets[local] as usize..self.offsets[local + 1] as usize];
        for condition in self.candidate_definitions(candidate) {
            budget.charge(1)?;
            if condition.local != issued.local
                || condition.definition == issued.definition
                || order(issued.read, condition.read).is_none_or(Ordering::is_gt)
            {
                continue;
            }
            let end = if order(condition.read, generation) == Some(Ordering::Less) {
                generation
            } else {
                condition.read
            };
            let mut redefined = false;
            for &(_, at, _) in definitions {
                budget.charge(1)?;
                if order(issued.read, at).is_some_and(Ordering::is_le)
                    && order(at, end) == Some(Ordering::Less)
                {
                    redefined = true;
                    break;
                }
            }
            if !redefined {
                return Ok(Some(condition.definition));
            }
        }
        Ok(None)
    }

    // A reborrow or activation can use a reference through a temporary.
    // Find the original borrow through the local on this straight line.
    // A loan issued in the meantime can still conflict with this use.
    pub(super) fn reborrow_read(
        &self,
        points: &Points,
        places: &Places,
        (candidate, activating): (Candidate, Option<u32>),
        (access, generation): (Location, Location),
        budget: &mut Budget,
    ) -> Check<Option<Location>> {
        use std::cmp::Ordering;
        let root = places[candidate.path].root;
        for parent in activating.into_iter().chain(self.ancestors(candidate)) {
            budget.charge(1)?;
            let loan = &places.loans[parent as usize];
            if places[loan.path].root != root {
                continue;
            }
            let read = self.generation(loan).ok_or("missing loan generation")?;
            let order = |left, right| points.straight_line_order(left, right);
            if order(read, access).is_some_and(Ordering::is_le)
                && !(order(read, generation).is_some_and(Ordering::is_le)
                    && order(generation, access) == Some(Ordering::Less))
            {
                return Ok(Some(read));
            }
        }
        Ok(None)
    }

    // The first selection encountered on the way back from the access.
    fn outermost_definition(
        &self,
        candidate: Candidate,
        budget: &mut Budget,
    ) -> Check<Option<ReachingDefinition>> {
        let mut outermost = None;
        for condition in self.candidate_definitions(candidate) {
            budget.charge(1)?;
            outermost = Some(condition);
        }
        Ok(outermost)
    }

    // Select a definition nested inside the query's existing selections.
    // A repeated selection adds nothing to the path it already describes.
    fn select(
        &mut self,
        condition: ReachingDefinition,
        outer: Option<NonZeroU32>,
        budget: &mut Budget,
    ) -> Check<Option<NonZeroU32>> {
        let mut previous = outer;
        while let Some(id) = previous {
            budget.charge(1)?;
            let selection = self.reaching[id.get() as usize - 1];
            if selection.condition == condition {
                return Ok(None);
            }
            previous = selection.outer;
        }
        let index = NonZeroU32::new(table_index(self.reaching.len() + 1)?)
            .ok_or("invalid reaching definition index")?;
        Ok(Some(
            *self
                .reaching_ids
                .entry((condition, outer))
                .or_insert_with(|| {
                    self.reaching.push(Selection { condition, outer });
                    index
                }),
        ))
    }

    pub(super) fn last_definition(&self, local: LocalId, at: Location) -> Option<Location> {
        let (defs, index) = Self::local_definitions(&self.definitions, &self.offsets, local, at);
        defs[..index]
            .iter()
            .rev()
            .take_while(|(_, def, _)| def.block == at.block)
            .find_map(|&(_, location, definition)| match definition {
                Definition::Store(Place::Local(_), _) | Definition::Live | Definition::View(..) => {
                    Some(location)
                }
                Definition::Store(..) => None,
            })
    }

    fn local_definitions<'a>(
        definitions: &'a [(LocalId, Location, Definition)],
        offsets: &[u32],
        local: LocalId,
        at: Location,
    ) -> (&'a [(LocalId, Location, Definition)], usize) {
        let range = offsets[local.index()] as usize..offsets[local.index() + 1] as usize;
        let defs = &definitions[range];
        let index = defs.partition_point(|&(_, def, _)| {
            (def.block.index(), def.point) < (at.block.index(), at.point)
        });
        (defs, index)
    }

    pub(super) fn value_source(
        &self,
        cx: &Context<'_>,
        points: &Points,
        value: ValueId,
    ) -> Option<NodeId> {
        let location = self.values[value.index()]?;
        let index = location.point - points.block(location.block).start;
        Some(cx.model.statements(&cx.blocks()[location.block.index()])[index as usize].source)
    }

    pub(super) fn ancestors(&self, candidate: Candidate) -> impl Iterator<Item = u32> + '_ {
        let mut parents = candidate.parents;
        std::iter::from_fn(move || {
            let index = parents.checked_sub(1)?;
            let parent = self.parents[index as usize];
            parents = parent.previous;
            Some(parent.loan)
        })
    }

    pub(super) fn permits(
        &self,
        candidate: Candidate,
        loan: u32,
        budget: &mut Budget,
    ) -> Check<bool> {
        for parent in self.ancestors(candidate) {
            budget.charge(1)?;
            if parent == loan {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn parent(&mut self, loan: u32, previous: u32) -> Check<u32> {
        let next = table_index(self.parents.len() + 1)?;
        Ok(*self.parent_ids.entry((loan, previous)).or_insert_with(|| {
            self.parents.push(Parent { loan, previous });
            next
        }))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the work budget and output buffer are reused independently for each path and program location"
    )]
    pub(super) fn resolve(
        &mut self,
        cx: &Context<'_>,
        points: &Points,
        places: &mut Places,
        path: PathId,
        location: Location,
        budget: &mut Budget,
        output: &mut Vec<Candidate>,
    ) -> Check<()> {
        self.resolve_from(cx, points, places, path, None, location, budget, output)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the initial reference is distinct from the remaining path and location during a chained dereference"
    )]
    pub(super) fn resolve_from(
        &mut self,
        cx: &Context<'_>,
        points: &Points,
        places: &mut Places,
        path: PathId,
        reference: Option<ValueId>,
        location: Location,
        budget: &mut Budget,
        output: &mut Vec<Candidate>,
    ) -> Check<()> {
        output.clear();
        self.work.clear();
        self.visited_values.clear();
        self.shared_borrows.clear();
        self.slot_searches.clear();
        self.repeated.clear();
        self.work.push(Query {
            cursor: reference.map_or(Cursor::Address(path, location), Cursor::Value),
            suffix: Vec::new(),
            fields: Vec::new(),
            fallback: path,
            opaque: None,
            parents: 0,
            definition: None,
            read_line: Some(points.straight_line_head(location.block)),
            segment: None,
            shared_borrow: 0,
        });
        loop {
            while let Some(search) = self
                .slot_searches
                .pop_if(|search| self.work.len() <= search.depth)
            {
                // No path through the slot's address produced a candidate,
                // as when each repeats a loan already on its chain. The
                // pointer was still reached through each chain's loans up
                // to the repetition.
                if output.len() > search.found {
                    self.repeated.truncate(search.repeated);
                } else if self.repeated.len() > search.repeated {
                    output.extend(self.repeated.drain(search.repeated..));
                } else {
                    output.push(search.candidate);
                }
            }
            let Some(mut query) = self.work.pop() else {
                break;
            };
            budget.charge(1)?;
            match query.cursor {
                Cursor::Address(path, location) => {
                    if places.has_guard_origins(cx, path) {
                        places.expand_guard_origins(cx, path, budget, &mut self.aliases)?;
                        for &origin in self.aliases.iter().rev() {
                            budget.charge(query.suffix.len() + query.fields.len())?;
                            let mut next = query.clone();
                            next.cursor = Cursor::Address(origin, location);
                            self.work.push(next);
                        }
                    } else if places[path].dereference {
                        let (pointer, deref) =
                            split_address(places, path, &mut query.suffix, budget)?;
                        // An opaque return or slot has fixed the address.
                        // Follow the pointer for permissions only. Further
                        // projections cannot distinguish its candidates.
                        if let Some((fixed, _)) = query.opaque {
                            query.suffix.clear();
                            query.fallback = fixed;
                        } else {
                            query.fallback = deref;
                        }
                        query.cursor = Cursor::Load(pointer, location);
                        self.work.push(query);
                    } else {
                        output.push(resolve_suffix(places, path, &query));
                    }
                }
                Cursor::Load(path, location) if !places[path].dereference => {
                    match places[path].root {
                        Root::Local(local) => {
                            let binding = &cx.model.locals(cx.body)[local.index()];
                            if matches!(binding.role, LocalRole::Parameter(_)) && !binding.mutable {
                                // A caller value in an immutable parameter slot has
                                // no other reaching definition.
                                output.push(fallback(places, &query));
                            } else {
                                extend_fields(places, path, &mut query.fields, budget)?;
                                let track =
                                    mutable_reference_slot(cx, binding.ty, &query.fields, budget)?;
                                self.load(points, places, &query, local, location, track, budget)?;
                            }
                        }
                        Root::Value(value) => {
                            extend_fields(places, path, &mut query.fields, budget)?;
                            query.cursor = Cursor::Value(value);
                            self.work.push(query);
                        }
                        Root::Static(_) => output.push(fallback(places, &query)),
                    }
                }
                Cursor::Value(value) => {
                    budget.charge(query.suffix.len() + query.fields.len())?;
                    // A traversal history changes neither the value nor the
                    // permissions already established for this query.
                    let mut key = Query {
                        shared_borrow: 0,
                        ..query.clone()
                    };
                    // Shared slice rests reached in different orders can
                    // select the same range. Compare their total offsets,
                    // retaining the original path for sibling loan checks.
                    if query.shared_borrow != 0 && key.suffix.len() > 1 {
                        key.suffix.dedup_by(|current, previous| {
                            if let (Step::Subslice(a, b), Step::Subslice(c, d)) =
                                (current, previous)
                                && let (Some(head), Some(tail)) =
                                    (a.checked_add(*c), b.checked_add(*d))
                            {
                                (*c, *d) = (head, tail);
                                true
                            } else {
                                false
                            }
                        });
                    }
                    if self.visited_values.insert(key) {
                        self.value(cx, points, places, (value, location), query, output, budget)?;
                    }
                }
                Cursor::Load(path, location) => {
                    let found = output.len();
                    self.load_slot(places, &query, (path, location), found, budget)?;
                }
                Cursor::External => output.push(fallback(places, &query)),
            }
        }
        output.sort_unstable();
        output.dedup();
        Ok(())
    }

    // A pointer loaded from behind another reference has no tracked value,
    // so the access keeps that pointer's referent as its identity. Reaching
    // the slot still goes through the loans that produced its address, so
    // search that address for the access's reborrow chain.
    fn load_slot(
        &mut self,
        places: &mut Places,
        query: &Query,
        (path, location): (PathId, Location),
        found: usize,
        budget: &mut Budget,
    ) -> Check<()> {
        budget.charge(query.suffix.len() + query.fields.len())?;
        let candidate = fallback(places, query);
        let slot = suffix_path(places, path, &query.fields);
        let search = Query {
            cursor: Cursor::Address(slot, location),
            suffix: Vec::new(),
            fields: Vec::new(),
            fallback: slot,
            opaque: Some((candidate.path, candidate.visit)),
            parents: query.parents,
            definition: query.definition,
            read_line: query.read_line,
            segment: query.segment,
            shared_borrow: 0,
        };
        if self.visited_values.insert(search.clone()) {
            self.slot_searches.push(SlotSearch {
                depth: self.work.len(),
                found,
                repeated: self.repeated.len(),
                candidate,
            });
            self.work.push(Query {
                shared_borrow: query.shared_borrow,
                ..search
            });
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the search tracks a local at a particular point and updates the caller's query and work budget independently"
    )]
    fn load(
        &mut self,
        points: &Points,
        places: &mut Places,
        query: &Query,
        local: LocalId,
        location: Location,
        track: bool,
        budget: &mut Budget,
    ) -> Check<()> {
        let head = points.straight_line_head(location.block);
        let segment = query.segment.filter(|&segment| segment == head);
        // A reborrow can carry the choice of a mutable reference across
        // another branch. Keep that choice for conflict checks even when
        // the final access no longer shares a straight line with its read.
        // Once the result address is fixed, following an argument across
        // another branch only supplies permissions for that address.
        // Nested selections still have to lead directly to their parent.
        let track = track
            && self.offsets[local.index() + 1] - self.offsets[local.index()] > 1
            && match query.definition {
                None => {
                    query.read_line == Some(head) || (query.parents != 0 && query.opaque.is_none())
                }
                Some(outer) => {
                    segment.is_some()
                        && points.straight_line_order(
                            location,
                            self.reaching[outer.get() as usize - 1].condition.definition,
                        ) == Some(std::cmp::Ordering::Less)
                }
            };
        let read = location;
        self.epoch += 1;
        let epoch = self.epoch;
        self.predecessors.clear();
        self.predecessors.push(location);
        let first_stop = self.stops.len();
        let mut crossed_entry = false;
        let mut reusable = true;
        while let Some(location) = self.predecessors.pop() {
            budget.charge(1)?;
            let block = location.block;
            let (defs, index) =
                Self::local_definitions(&self.definitions, &self.offsets, local, location);
            let mut found = false;
            for &(_, at, definition) in defs[..index].iter().rev() {
                if at.block != block {
                    break;
                }
                budget.charge(1)?;
                let mut next = query.clone();
                let straight =
                    points.straight_line_order(at, read) == Some(std::cmp::Ordering::Less);
                if !straight {
                    next.read_line = None;
                }
                next.segment = segment.filter(|_| straight);
                budget.charge(next.fields.len() + next.suffix.len())?;
                match definition {
                    Definition::Store(place, value) => {
                        // A projected write can stop a search for one field
                        // while a sibling still needs earlier definitions.
                        reusable &= matches!(place, Place::Local(_));
                        self.steps.clear();
                        let stored = places.intern(place);
                        extend_fields(places, stored, &mut self.steps, budget)?;
                        if !next.fields.ends_with(&self.steps) {
                            continue;
                        }
                        next.fields.truncate(next.fields.len() - self.steps.len());
                        next.cursor = Cursor::Value(value);
                    }
                    Definition::View(place, true) => {
                        next.cursor = Cursor::Address(places.intern(place), at);
                    }
                    Definition::View(place, false) => {
                        next.cursor = Cursor::Load(places.intern(place), at);
                    }
                    Definition::Live => {
                        // The parameter value or the caller's memory is an
                        // external base. Retain the original pointer recipe
                        // without following a fallback into another value.
                        next.cursor = Cursor::External;
                    }
                }
                // A definition earlier on the same straight-line path is
                // unique. Keep the selected definition at a control-flow join.
                found = true;
                if track && !straight {
                    let condition = ReachingDefinition {
                        local,
                        read,
                        definition: at,
                    };
                    // A repeated selection closes a cycle. The search from
                    // its first selection also reaches every way out of the
                    // cycle, with the cycle's selections checked once.
                    let Some(id) = self.select(condition, query.definition, budget)? else {
                        break;
                    };
                    next.definition = Some(id);
                    next.segment = Some(points.straight_line_head(at.block));
                }
                self.work.push(next);
                break;
            }
            if found {
                if crossed_entry && reusable {
                    // This is an optional cache. Bound its space even for
                    // wide joins and continue the original walk if full.
                    if self.stops.len() < 65_536 {
                        self.stops.push(location);
                    } else {
                        reusable = false;
                    }
                }
            } else {
                if !crossed_entry {
                    crossed_entry = true;
                    if reusable && let Some(range) = self.entry_writes.get(&(local, read.block)) {
                        // Replay in DFS order. Each stop still applies this
                        // read's straight-line, parent and field conditions.
                        self.predecessors
                            .extend(self.stops[range.clone()].iter().rev().copied());
                        reusable = false;
                        continue;
                    }
                }
                let start = points.block(block).start;
                for (point, predecessor) in points.before(start, block) {
                    if self.seen[predecessor.index()] != epoch {
                        self.seen[predecessor.index()] = epoch;
                        let position = Location {
                            block: predecessor,
                            point,
                        };
                        self.predecessors.push(position);
                    }
                }
            }
        }
        if reusable && first_stop != self.stops.len() {
            self.entry_writes
                .insert((local, read.block), first_stop..self.stops.len());
        } else {
            self.stops.truncate(first_stop);
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "value propagation writes candidates separately from its mutable place lookup and query state"
    )]
    fn value(
        &mut self,
        cx: &Context<'_>,
        points: &Points,
        places: &mut Places,
        (value, origin): (ValueId, Location),
        mut query: Query,
        output: &mut Vec<Candidate>,
        budget: &mut Budget,
    ) -> Check<()> {
        let Some(location) = self.values[value.index()] else {
            output.push(fallback(places, &query));
            return Ok(());
        };
        let head = points.straight_line_head(location.block);
        if query.read_line != Some(head) {
            query.read_line = None;
        }
        if query.segment != Some(head) {
            query.segment = None;
        }
        match cx.value(value).kind {
            Rvalue::Borrow(place, borrow) if query.fields.is_empty() => {
                let path = places.intern(place);
                let mut generated = places.generated(value)?.peekable();
                if places.has_guard_origins(cx, path) {
                    let mut aliases = std::mem::take(&mut self.aliases);
                    places.expand_guard_origins(cx, path, budget, &mut aliases)?;
                    for &origin in &aliases {
                        let loan =
                            generated.next_if(|&loan| places.loans[loan as usize].path == origin);
                        budget.charge(query.suffix.len())?;
                        self.borrow_path(
                            places,
                            query.clone(),
                            origin,
                            location,
                            loan,
                            (value, borrow),
                            output,
                            budget,
                        )?;
                    }
                    self.aliases = aliases;
                } else {
                    self.borrow_path(
                        places,
                        query,
                        path,
                        location,
                        generated.next(),
                        (value, borrow),
                        output,
                        budget,
                    )?;
                }
                return Ok(());
            }
            Rvalue::Constrain(input) => query.cursor = Cursor::Value(input),
            Rvalue::Read(place, _) => query.cursor = Cursor::Load(places.intern(place), location),
            Rvalue::Aggregate(index) if !query.fields.is_empty() => {
                let field = match query.fields.pop().ok_or("missing provenance field")? {
                    Step::Tuple(field) | Step::Field(field) | Step::UnionField(field) => field,
                    Step::Index(index) => u32::try_from(offset(index)).unwrap_or(u32::MAX),
                    _ => u32::MAX,
                };
                let fields = &cx.model.aggregates[index as usize].fields;
                let range = fields.start as usize..fields.end as usize;
                let Some((_, input)) = cx.model.fields[range]
                    .iter()
                    .find(|&&(key, _)| key == field)
                else {
                    output.push(fallback(places, &query));
                    return Ok(());
                };
                query.cursor = Cursor::Value(*input);
            }
            Rvalue::Repeat(input)
                if matches!(query.fields.last(), Some(Step::Index(_) | Step::Dynamic(_))) =>
            {
                query.fields.pop();
                query.cursor = Cursor::Value(input);
            }
            Rvalue::Call {
                args, signature, ..
            } => {
                let Some((result, mutable)) = returned_reference(cx, value, &query.fields, budget)?
                else {
                    output.push(fallback(places, &query));
                    return Ok(());
                };
                let mut from_argument = false;
                // An argument's own type can name another caller region than
                // the parameter it initializes; the callee's signature still
                // relates that parameter to the result.
                let declared = match cx.types.get(signature) {
                    Shape::Function {
                        parameters, result, ..
                    } => reference_at(cx, result, &query.fields, budget)?
                        .map(|(region, _)| (region, cx.types.lists.get(parameters))),
                    _ => None,
                };
                let mut stacks = std::mem::take(&mut self.argument_references);
                let mut declared_held = Vec::new();
                for (index, &arg) in cx.arguments(args).iter().enumerate() {
                    budget.charge(1)?;
                    // The result can reborrow a reference argument or move a
                    // reference that a by-value argument holds.
                    stacks.clear();
                    argument_references(cx, cx.value(arg).ty, result, &mut stacks, budget)?;
                    if let Some((region, parameters)) = declared
                        && let Some(&parameter) = parameters.get(index)
                    {
                        declared_held.clear();
                        argument_references(cx, parameter, region, &mut declared_held, budget)?;
                        for fields in declared_held.drain(..) {
                            budget.charge(stacks.len())?;
                            if !stacks.contains(&fields) {
                                stacks.push(fields);
                            }
                        }
                    }
                    if !stacks.is_empty() {
                        if !query.fields.is_empty()
                            || mutable && matches!(query.suffix.last(), Some(Step::Field(_)))
                        {
                            // The result can contain a reference or expose
                            // fields through one. Keep the result's address
                            // for those fields and follow the argument for
                            // permission to reborrow.
                            if query.opaque.is_none() {
                                let result = places.opaque_result(value);
                                let field = suffix_path(places, result, &query.fields);
                                let referent = places.project(field, Step::Deref(mutable));
                                // A mutable result read after its call on the
                                // same straight path is from this visit unless
                                // its definition came from before that path.
                                let visit = if mutable
                                    && points.straight_line_order(location, origin)
                                        == Some(std::cmp::Ordering::Less)
                                {
                                    if query.read_line.is_some() {
                                        Visit::Current
                                    } else {
                                        Visit::Previous
                                    }
                                } else {
                                    Visit::Unknown
                                };
                                query.opaque =
                                    Some((suffix_path(places, referent, &query.suffix), visit));
                            }
                            query.fields.clear();
                            query.suffix.clear();
                        }
                        from_argument = true;
                        for fields in &stacks {
                            budget.charge(fields.len())?;
                            let mut next = query.clone();
                            next.cursor = Cursor::Value(arg);
                            next.fields.clone_from(fields);
                            self.work.push(next);
                        }
                    }
                }
                self.argument_references = stacks;
                if !from_argument {
                    output.push(fallback(places, &query));
                }
                return Ok(());
            }
            _ => {
                output.push(fallback(places, &query));
                return Ok(());
            }
        }
        self.work.push(query);
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the starting path and loan must remain distinct from the projected query and candidate buffer"
    )]
    fn borrow_path(
        &mut self,
        places: &mut Places,
        mut query: Query,
        path: PathId,
        location: Location,
        loan: Option<u32>,
        (value, borrow): (ValueId, BorrowKind),
        output: &mut Vec<Candidate>,
        budget: &mut Budget,
    ) -> Check<()> {
        if let Some(loan) = loan {
            if self.permits(
                Candidate {
                    path,
                    visit: Visit::Unknown,
                    parents: query.parents,
                    definition: query.definition,
                },
                loan,
                budget,
            )? {
                // A repeated loan is a later visit to a reborrow already on
                // the chain. While the path still selects the definitions it
                // reads, follow it until a selection repeats, so that the
                // earlier visit's chain is checked as well.
                if query.definition.is_none() || query.segment.is_none() {
                    // Every query below an open slot search belongs to it.
                    if !self.slot_searches.is_empty() {
                        self.repeated.push(resolve_suffix(places, path, &query));
                    }
                    return Ok(());
                }
            } else {
                query.parents = self.parent(loan, query.parents)?;
            }
        } else if query.opaque.is_none()
            && places[path].shared
            && !places[path].raw
            && !borrow.mutable()
        {
            self.follow_shared_borrow(&mut query, path, value, budget)?;
        }
        if places[path].raw {
            // A raw access creates a reference independently of other
            // accesses through the pointer. Track safe reborrows from
            // that reference using the reference value's identity.
            // The first dereference can go through a local rather than
            // directly through the result. Register its indirect uses too.
            let root = places.opaque_result(value);
            let referent = places.project(root, Step::Deref(borrow.mutable()));
            output.push(resolve_suffix(places, referent, &query));
        } else {
            query.cursor = Cursor::Address(path, location);
            self.work.push(query);
        }
        Ok(())
    }

    fn follow_shared_borrow(
        &mut self,
        query: &mut Query,
        path: PathId,
        value: ValueId,
        budget: &mut Budget,
    ) -> Check<()> {
        let mut previous = query.shared_borrow;
        while let Some(index) = previous.checked_sub(1) {
            budget.charge(1)?;
            let borrow = &self.shared_borrows[index as usize];
            if borrow.value == value && borrow.path == path {
                if query.suffix.len() > borrow.suffix {
                    // Repeated iterations can reach arbitrarily deep into
                    // this frozen referent. Its enclosing place covers them
                    // with the same loan permissions.
                    query.suffix.clear();
                }
                return Ok(());
            }
            previous = borrow.previous;
        }
        self.shared_borrows.push(SharedBorrow {
            value,
            path,
            suffix: query.suffix.len(),
            previous: query.shared_borrow,
        });
        query.shared_borrow = table_index(self.shared_borrows.len())?;
        Ok(())
    }
}

fn returned_reference(
    cx: &Context<'_>,
    value: ValueId,
    fields: &[Step],
    budget: &mut Budget,
) -> Check<Option<(Region, bool)>> {
    reference_at(cx, cx.value(value).ty, fields, budget)
}

// The reference that `fields` select in a value of type `ty`, with its region
// in terms of `ty`'s own regions.
fn reference_at(
    cx: &Context<'_>,
    ty: TypeId,
    fields: &[Step],
    budget: &mut Budget,
) -> Check<Option<(Region, bool)>> {
    let mut arguments = Vec::new();
    let Some(ty) = projected_type(cx, ty, fields, &mut arguments, budget)? else {
        return Ok(None);
    };
    Ok(match cx.types.get(ty) {
        Shape::Reference(mutable, region, _) => {
            let region = applied_region(region, &arguments);
            (!matches!(region, Region::Static | Region::Erased)).then_some((region, mutable))
        }
        _ => None,
    })
}

// Whether `fields` select a mutable reference in a local of type `ty`
// through tuple and struct fields alone, as the pointer slot of a tuple that
// an `if` or `match` produces. Each definition of the local that reaches a
// read then gives the slot a distinct pointer on its own path, so a loan
// issued on another path does not reach an access through it.
fn mutable_reference_slot(
    cx: &Context<'_>,
    ty: TypeId,
    fields: &[Step],
    budget: &mut Budget,
) -> Check<bool> {
    if !fields.iter().all(|&step| match step {
        Step::Tuple(_) => true,
        Step::Field(field) => field != BOX_PAYLOAD,
        _ => false,
    }) {
        return Ok(false);
    }
    Ok(projected_type(cx, ty, fields, &mut Vec::new(), budget)?
        .is_some_and(|ty| matches!(cx.types.get(ty), Shape::Reference(true, ..))))
}

// The type that `fields` select in a value of type `ty`. `arguments` holds
// the selected type's owner's lifetime arguments in terms of `ty`'s regions.
fn projected_type(
    cx: &Context<'_>,
    mut ty: TypeId,
    fields: &[Step],
    arguments: &mut Vec<Region>,
    budget: &mut Budget,
) -> Check<Option<TypeId>> {
    for &field in fields.iter().rev() {
        budget.charge(1)?;
        ty = match (cx.types.get(ty), field) {
            (Shape::Tuple(fields), Step::Tuple(index)) => {
                cx.types.lists.get(fields)[index as usize]
            }
            (Shape::Aggregate(..), Step::Field(field) | Step::UnionField(field)) => {
                field_type(cx, ty, field, arguments, budget)?
            }
            (
                Shape::Array(element, _) | Shape::DependentArray(element, _),
                Step::Index(_) | Step::Dynamic(_),
            ) => element,
            _ => return Ok(None),
        };
    }
    Ok(Some(ty))
}

// A field's declared type names its owner's lifetime parameters, which the
// owner's lifetime arguments replace, in terms of `arguments` for an owner
// that is itself a declared field. An applied field type already holds the
// owner's arguments.
fn field_type(
    cx: &Context<'_>,
    owner: TypeId,
    field: u32,
    arguments: &mut Vec<Region>,
    budget: &mut Budget,
) -> Check<TypeId> {
    if cx
        .aggregates
        .applied_field(owner, field)
        .resolved()
        .is_none()
        && let Shape::Aggregate(_, _, lifetimes, _) = cx.types.get(owner)
    {
        let owner_arguments = cx.types.region_lists.get(lifetimes);
        budget.charge(owner_arguments.len())?;
        let applied: Vec<_> = owner_arguments
            .iter()
            .map(|&region| applied_region(region, arguments))
            .collect();
        *arguments = applied;
    }
    Ok(cx.aggregates.field_type(owner, field))
}

fn applied_region(region: Region, arguments: &[Region]) -> Region {
    match region {
        Region::Bound { depth: 0, index } => {
            arguments.get(index as usize).copied().unwrap_or(region)
        }
        _ => region,
    }
}

// The places in a by-value argument of type `ty` that hold a reference with
// `region`: the argument itself when it is such a reference, else the fields
// of its tuples and structs and of each enum variant. Each place is a field
// stack, innermost step first, as `Query::fields` holds it.
fn argument_references(
    cx: &Context<'_>,
    ty: TypeId,
    region: Region,
    output: &mut Vec<Vec<Step>>,
    budget: &mut Budget,
) -> Check<()> {
    if let Shape::Reference(_, held, _) = cx.types.get(ty) {
        if held == region {
            output.push(Vec::new());
        }
        return Ok(());
    }
    if !cx.types.has_regions(ty) {
        return Ok(());
    }
    let mut work = vec![(ty, Vec::new(), Vec::new())];
    while let Some((ty, steps, arguments)) = work.pop() {
        budget.charge(1 + steps.len())?;
        match cx.types.get(ty) {
            Shape::Reference(_, held, _) => {
                if applied_region(held, &arguments) == region {
                    output.push(steps.iter().rev().copied().collect());
                }
            }
            _ if steps.len() == MAX_ARGUMENT_DEPTH || !cx.types.has_regions(ty) => {}
            Shape::Tuple(elements) => {
                for (index, &element) in cx.types.lists.get(elements).iter().enumerate() {
                    let mut next = steps.clone();
                    next.push(Step::Tuple(table_index(index)?));
                    work.push((element, next, arguments.clone()));
                }
            }
            Shape::Aggregate(_, nominal, ..) if !cx.aggregates.is_union(cx.types, ty) => {
                for variant in cx.aggregates.variants(nominal) {
                    for field in variant.fields.clone() {
                        let mut applied = arguments.clone();
                        let child = field_type(cx, ty, field, &mut applied, budget)?;
                        let mut next = steps.clone();
                        next.push(Step::Field(field));
                        work.push((child, next, applied));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

// Argument types nest only a few aggregates deep around a returned reference.
const MAX_ARGUMENT_DEPTH: usize = 4;

pub(super) fn split_address(
    places: &Places,
    mut path: PathId,
    suffix: &mut Vec<Step>,
    budget: &mut Budget,
) -> Check<(PathId, PathId)> {
    while let Some((parent, step)) = places[path].projection {
        budget.charge(1)?;
        if step.dereference() {
            return Ok((parent, path));
        }
        suffix.push(step);
        path = parent;
    }
    unreachable!()
}

fn extend_fields(
    places: &Places,
    mut path: PathId,
    fields: &mut Vec<Step>,
    budget: &mut Budget,
) -> Check<()> {
    while let Some((parent, step)) = places[path].projection {
        budget.charge(1)?;
        fields.push(step);
        path = parent;
    }
    Ok(())
}

fn fallback(places: &mut Places, query: &Query) -> Candidate {
    resolve_suffix(places, query.fallback, query)
}

fn resolve_suffix(places: &mut Places, path: PathId, query: &Query) -> Candidate {
    let (path, visit) = query
        .opaque
        .unwrap_or_else(|| (suffix_path(places, path, &query.suffix), Visit::Unknown));
    Candidate {
        path,
        visit,
        parents: query.parents,
        definition: query.definition,
    }
}

fn suffix_path(places: &mut Places, mut path: PathId, suffix: &[Step]) -> PathId {
    for &step in suffix.iter().rev() {
        path = places.project(path, step);
    }
    path
}
