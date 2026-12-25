use crate::fasthash::{HashMap, HashSet};
use crate::names::types::ir::table_index;
use crate::names::types::store::length_words;
use std::ops::Range;

use super::{
    AggregateOp, BOX_PAYLOAD, BorrowKind, Budget, Check, Context, DefId, LoanFacts, LocalId,
    LocalRole, PathId, Place, ProjectionKind, Rvalue, Shape, SliceProjection, ValueId,
};
pub(super) use crate::names::types::store::array_length as offset;

#[derive(Clone, Copy, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub(super) enum Root {
    Local(LocalId),
    Value(ValueId),
    Static(DefId),
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub(super) enum Step {
    Deref(bool),
    RawDeref(bool),
    Tuple(u32),
    Field(u32),
    UnionField(u32),
    Index([u32; 2]),
    Range([u32; 2], [u32; 2]),
    FromEnd(u32, u32),
    Subslice(u32, u32),
    Dynamic(ValueId),
}

impl Step {
    pub(super) fn dereference(self) -> bool {
        matches!(self, Self::Deref(_) | Self::RawDeref(_))
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum SlotKind {
    Exclusive,
    Other,
}

#[derive(Clone, Copy)]
pub(super) struct Path {
    pub(super) root: Root,
    pub(super) projection: Option<(PathId, Step)>,
    pub(super) shared: bool,
    depth: u32,
    pub(super) deref_count: u32,
    pub(super) dereference: bool,
    pub(super) raw: bool,
    slot_kind: SlotKind,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Kind {
    Shared,
    Mutable,
    TwoPhase,
}

#[derive(Clone, Copy)]
pub(super) struct Loan {
    pub(super) value: ValueId,
    pub(super) path: PathId,
    pub(super) region: u32,
    pub(super) kind: Kind,
}

#[derive(Default)]
pub(super) struct Places {
    paths: Vec<Path>,
    visible: Vec<PathId>,
    published: Vec<Option<PathId>>,
    pub(super) loans: Vec<Loan>,
    roots: HashMap<Root, PathId>,
    children: HashMap<(PathId, Step), PathId>,
    projections: Vec<PathId>,
    generated: HashMap<ValueId, u32>,
    borrowed: HashSet<Root>,
    capture_paths: HashMap<u32, PathId>,
    through: HashSet<Root>,
    discarded_reads: Vec<PathId>,
    alias_work: Vec<PathId>,
    alias_steps: Vec<Step>,
    alias_seen: HashSet<PathId>,
    tin: Vec<u32>,
    tout: Vec<u32>,
    root_indirection_loans: HashMap<Root, Range<usize>>,
    indirection_loans: Vec<(u32, u32)>,
}

impl Places {
    pub(super) fn projections(&mut self, cx: &Context<'_>, budget: &mut Budget) -> Check<()> {
        let Context {
            model,
            body,
            types,
            aggregates,
        } = *cx;
        self.paths.clear();
        self.visible.clear();
        self.published.clear();
        self.loans.clear();
        self.roots.clear();
        self.children.clear();
        self.projections.clear();
        self.generated.clear();
        self.borrowed.clear();
        self.capture_paths.clear();
        self.through.clear();
        self.tin.clear();
        self.tout.clear();
        self.root_indirection_loans.clear();
        self.indirection_loans.clear();
        for projection in &model.projections[body.projections.indices()] {
            budget.charge(1)?;
            let step = match projection.kind {
                ProjectionKind::Dereference {
                    mutable, raw: true, ..
                } => Step::RawDeref(mutable),
                ProjectionKind::Dereference { mutable, .. } => Step::Deref(mutable),
                ProjectionKind::OwnedDeref { .. } => Step::Field(BOX_PAYLOAD),
                ProjectionKind::Field {
                    selection: AggregateOp::TupleField(field),
                    ..
                } => Step::Tuple(field),
                ProjectionKind::Field {
                    owner,
                    selection: AggregateOp::Field(field),
                } => {
                    if aggregates.is_union(types, owner) {
                        Step::UnionField(field)
                    } else {
                        Step::Field(field)
                    }
                }
                ProjectionKind::Field { .. } => unreachable!(),
                ProjectionKind::Elements { first, .. } => Step::Index(first),
                ProjectionKind::Subarray { first, .. } => {
                    let Shape::Array(_, length) = types.get(projection.ty) else {
                        unreachable!()
                    };
                    let end = offset(first) + offset(length);
                    Step::Range(first, length_words(end))
                }
                ProjectionKind::Slice(SliceProjection::Index(index)) => Step::Index([index, 0]),
                ProjectionKind::Slice(SliceProjection::FromEnd(index, minimum)) => {
                    Step::FromEnd(index, minimum)
                }
                ProjectionKind::Slice(SliceProjection::Subslice(prefix, suffix)) => {
                    Step::Subslice(prefix, suffix)
                }
                ProjectionKind::Slice(SliceProjection::Range(start, _)) => Step::Dynamic(start),
                ProjectionKind::Index { index, .. } => Step::Dynamic(index),
            };
            let parent = self.place(projection.base);
            let id = self.project(parent, step);
            self.publish(id);
            self.projections.push(id);
        }
        Ok(())
    }

    pub(super) fn build(
        &mut self,
        cx: &Context<'_>,
        proof: &LoanFacts<'_>,
        budget: &mut Budget,
    ) -> Check<()> {
        self.projections(cx, budget)?;
        self.discarded_reads.clear();
        let first = cx.body.values.first();
        let mut aliases = Vec::new();
        for (index, value) in cx.model.values[cx.body.values.indices()].iter().enumerate() {
            budget.charge(1)?;
            if let Rvalue::Borrow(place, borrow) = value.kind {
                let mutable = borrow.mutable();
                let id = ValueId::new(index);
                let path = self.intern(place);
                let paths: &[PathId] = if self.has_guard_origins(cx, path) {
                    self.expand_guard_origins(cx, path, budget, &mut aliases)?;
                    &aliases
                } else {
                    std::slice::from_ref(&path)
                };
                let start = table_index(self.loans.len())?;
                if let Some(region) = cx.reference_region(id, proof) {
                    let kind = if cx.model.two_phase.contains_key(&(first + index)) {
                        Kind::TwoPhase
                    } else if mutable {
                        Kind::Mutable
                    } else {
                        Kind::Shared
                    };
                    for &path in paths {
                        self.publish(path);
                        if self[path].shared && !mutable {
                            continue;
                        }
                        let root = self[path].root;
                        if self[path].dereference {
                            self.through.insert(root);
                        } else {
                            self.borrowed.insert(root);
                        }
                        self.loans.push(Loan {
                            value: id,
                            path,
                            region,
                            kind,
                        });
                    }
                } else {
                    for &path in paths {
                        self.publish(path);
                    }
                }
                let end = table_index(self.loans.len())?;
                if matches!(borrow, BorrowKind::MutableCapture) {
                    for slot in start..end {
                        let captured = self.loans[slot as usize].path;
                        if self[captured].dereference {
                            self.capture_paths.insert(slot, captured);
                        }
                    }
                }
                if !mutable
                    && start != end
                    && cx.body.guard_index.is_some()
                    && self[path].dereference
                    && let Some(anchor) = self.guard_storage(cx, self[path].root)
                {
                    for slot in start..end {
                        self.capture_paths.insert(slot, anchor);
                    }
                }
                if start != end {
                    self.generated.insert(id, start);
                }
                self.publish(path);
            } else if let Rvalue::Repeat(mut input) = value.kind
                && matches!(cx.types.get(value.ty), Shape::Array(_, [0, 0]))
            {
                loop {
                    budget.charge(1)?;
                    match cx.value(input).kind {
                        Rvalue::Constrain(operand) => input = operand,
                        Rvalue::Read(place, _) => {
                            let path = self.intern(place);
                            if self.published[path.index()].is_none()
                                && self.discarded_reads.last() != Some(&path)
                            {
                                self.discarded_reads.push(path);
                            }
                            break;
                        }
                        _ => break,
                    }
                }
            }
        }
        // An index uses the value already read by its producer. Preserve
        // any place read by that producer in the canonical overlap index.
        for projection in &cx.model.projections[cx.body.projections.indices()] {
            if let ProjectionKind::Index { index, .. } = projection.kind
                && let Rvalue::Read(place, _) = cx.value(index).kind
            {
                budget.charge(1)?;
                self.place(place);
            }
        }
        // Zero repeats still evaluate their operand even though no element
        // carries the result. Retain its observed place after the borrow roots.
        for index in 0..self.discarded_reads.len() {
            self.publish(self.discarded_reads[index]);
        }
        Ok(())
    }

    // A shared reborrow of a guard's exclusive reference needs the guard
    // binding's storage. Copying a shared pattern reference does not.
    fn guard_storage(&self, cx: &Context<'_>, root: Root) -> Option<PathId> {
        let Root::Local(local) = root else {
            return None;
        };
        let data = &cx.model.locals(cx.body)[local.index()];
        if let LocalRole::GuardView(view) = data.role
            && cx.model.guard_views[view as usize].by_ref
            && matches!(cx.types.get(data.ty), Shape::Reference(true, ..))
        {
            return self.root_path(root);
        }
        None
    }

    // Captures and guard reborrows may need a slot as well as the referent.
    // Keep this path out of the produced pointer's provenance.
    pub(super) fn capture_path(&self, loan: u32) -> Option<PathId> {
        self.capture_paths.get(&loan).copied()
    }

    pub(super) fn generated(&self, value: ValueId) -> Check<Range<u32>> {
        let Some(&start) = self.generated.get(&value) else {
            return Ok(0..0);
        };
        let next = start + 1;
        let tail = &self.loans[next as usize..];
        let len = if tail.first().is_some_and(|loan| loan.value == value) {
            tail.partition_point(|loan| loan.value == value)
        } else {
            0
        };
        Ok(start..next + table_index(len)?)
    }

    pub(super) fn has_guard_origins(&self, cx: &Context<'_>, path: PathId) -> bool {
        cx.body.guard_index.is_some()
            && matches!(self[path].root, Root::Local(local) if !cx.model.guard_origins(cx.body, local).is_empty())
    }

    pub(super) fn expand_guard_origins(
        &mut self,
        cx: &Context<'_>,
        path: PathId,
        budget: &mut Budget,
        output: &mut Vec<PathId>,
    ) -> Check<()> {
        output.clear();
        self.alias_work.clear();
        self.alias_seen.clear();
        self.alias_work.push(path);
        while let Some(path) = self.alias_work.pop() {
            budget.charge(1)?;
            if !self.alias_seen.insert(path) {
                continue;
            }
            let origins = match self[path].root {
                Root::Local(local) => cx.model.guard_origins(cx.body, local),
                _ => &[],
            };
            if origins.is_empty() {
                output.push(path);
                continue;
            }
            self.alias_steps.clear();
            let mut suffix = path;
            while let Some((parent, step)) = self[suffix].projection {
                budget.charge(1)?;
                self.alias_steps.push(step);
                suffix = parent;
            }
            for &origin in origins.iter().rev() {
                budget.charge(1 + self.alias_steps.len())?;
                let mut base = self.place(origin);
                for index in (0..self.alias_steps.len()).rev() {
                    base = self.project(base, self.alias_steps[index]);
                    self.publish(base);
                }
                self.alias_work.push(base);
            }
        }
        Ok(())
    }

    pub(super) fn place(&mut self, place: Place) -> PathId {
        let id = self.intern(place);
        self.publish(id);
        id
    }

    pub(super) fn intern(&mut self, place: Place) -> PathId {
        let root = match place {
            Place::Local(local) => Root::Local(local),
            Place::Static(def) => Root::Static(def),
            Place::Temporary(value) => Root::Value(value),
            Place::Projection(id) => return self.projections[id.index()],
        };
        *self.roots.entry(root).or_insert_with(|| {
            let id = PathId::new(self.paths.len());
            self.published.push(None);
            self.paths.push(Path {
                root,
                projection: None,
                shared: false,
                depth: 0,
                deref_count: 0,
                dereference: false,
                raw: false,
                slot_kind: if matches!(root, Root::Local(_)) {
                    SlotKind::Exclusive
                } else {
                    SlotKind::Other
                },
            });
            id
        })
    }

    pub(super) fn project(&mut self, parent: PathId, step: Step) -> PathId {
        let base = &self.paths[parent.index()];
        let path = Path {
            root: base.root,
            projection: Some((parent, step)),
            shared: match step {
                Step::RawDeref(mutable) => !mutable,
                _ => base.shared || step == Step::Deref(false),
            },
            depth: base.depth + 1,
            deref_count: base.deref_count + u32::from(step.dereference()),
            dereference: base.dereference || step.dereference(),
            raw: base.raw || matches!(step, Step::RawDeref(_)),
            slot_kind: if base.slot_kind == SlotKind::Exclusive
                && matches!(step, Step::Field(_) | Step::Tuple(_) | Step::Deref(true))
            {
                SlotKind::Exclusive
            } else {
                SlotKind::Other
            },
        };
        *self.children.entry((parent, step)).or_insert_with(|| {
            let id = PathId::new(self.paths.len());
            self.published.push(None);
            self.paths.push(path);
            id
        })
    }

    fn publish(&mut self, id: PathId) {
        if self.published[id.index()].is_none() {
            debug_assert!(
                self[id]
                    .projection
                    .is_none_or(|(parent, _)| self.published[parent.index()].is_some())
            );
            self.published[id.index()] = Some(PathId::new(self.visible.len()));
            self.visible.push(id);
        }
    }

    pub(super) fn published(&self, id: PathId) -> Check<PathId> {
        self.published[id.index()].ok_or("missing published loan path")
    }

    pub(super) fn visible_paths(&self) -> impl Iterator<Item = Check<Path>> + '_ {
        self.visible.iter().map(|&id| {
            let mut path = self[id];
            if let Some((parent, step)) = path.projection {
                path.projection = Some((self.published(parent)?, step));
            }
            Ok(path)
        })
    }

    pub(super) fn prepare_place_index(&mut self, budget: &mut Budget) -> Check<()> {
        let count = self.paths.len();
        budget.charge(count + self.loans.len())?;
        self.tin.clear();
        self.tout.clear();
        self.tin.resize(count, 0);
        self.tout.resize(count, 0);
        let mut child_counts = vec![0u32; count];
        let mut roots = Vec::new();
        for (index, path) in self.paths.iter().enumerate() {
            if let Some((parent, _)) = path.projection {
                child_counts[parent.index()] += 1;
            } else {
                roots.push(table_index(index)?);
            }
        }
        let mut offsets = vec![0usize; count + 1];
        for index in 0..count {
            offsets[index + 1] = offsets[index] + child_counts[index] as usize;
        }
        let mut children = vec![0u32; offsets[count]];
        let mut cursor = offsets[..count].to_vec();
        for (index, path) in self.paths.iter().enumerate() {
            if let Some((parent, _)) = path.projection {
                let slot = &mut cursor[parent.index()];
                children[*slot] = table_index(index)?;
                *slot += 1;
            }
        }
        let mut stack = Vec::with_capacity(roots.len().max(16));
        let mut timer = 0u32;
        for root in roots {
            stack.push((root, false));
            while let Some((node, exiting)) = stack.pop() {
                let idx = node as usize;
                if exiting {
                    self.tout[idx] = timer - 1;
                } else {
                    self.tin[idx] = timer;
                    timer += 1;
                    stack.push((node, true));
                    for &child in children[offsets[idx]..offsets[idx + 1]].iter().rev() {
                        stack.push((child, false));
                    }
                }
            }
        }
        self.root_indirection_loans.clear();
        self.indirection_loans.clear();
        let mut by_root = Vec::new();
        for (loan, entry) in self.loans.iter().enumerate() {
            let path = self.paths[entry.path.index()];
            if path.dereference {
                by_root.push((path.root, self.tin[entry.path.index()], table_index(loan)?));
            }
        }
        by_root.sort_unstable();
        self.indirection_loans.reserve(by_root.len());
        let mut start = 0;
        while start < by_root.len() {
            let root = by_root[start].0;
            let mut end = start + 1;
            while end < by_root.len() && by_root[end].0 == root {
                end += 1;
            }
            self.root_indirection_loans.insert(root, start..end);
            for &(_, tin, loan) in &by_root[start..end] {
                self.indirection_loans.push((tin, loan));
            }
            start = end;
        }
        Ok(())
    }

    pub(super) fn indirection_loans_for_root(&self, root: Root) -> &[(u32, u32)] {
        self.root_indirection_loans
            .get(&root)
            .map_or(&[], |range| &self.indirection_loans[range.clone()])
    }

    pub(super) fn indirection_loans_under(&self, prefix: PathId) -> &[(u32, u32)] {
        let target = &self[prefix];
        let slice = self.indirection_loans_for_root(target.root);
        if target.depth == 0 || prefix.index() >= self.tin.len() {
            return slice;
        }
        let start_tin = self.tin[prefix.index()];
        let end_tin = self.tout[prefix.index()];
        let lo = slice.partition_point(|&(tin, _)| tin <= start_tin);
        let hi = lo + slice[lo..].partition_point(|&(tin, _)| tin <= end_tin);
        &slice[lo..hi]
    }

    pub(super) fn through_root(&self, path: PathId, root: Root) -> bool {
        self[path].root == root && self[path].dereference
    }

    pub(super) fn exclusive_slot(&self, path: PathId) -> bool {
        self[path].slot_kind == SlotKind::Exclusive
    }

    pub(super) fn through_place(
        &self,
        mut path: PathId,
        prefix: PathId,
        budget: &mut Budget,
    ) -> Check<bool> {
        let target = &self[prefix];
        if target.depth == 0 {
            return Ok(self.through_root(path, target.root));
        }
        let candidate = &self[path];
        if candidate.root != target.root || candidate.deref_count <= target.deref_count {
            return Ok(false);
        }
        if path.index() < self.tin.len() && prefix.index() < self.tin.len() {
            let tin = self.tin[path.index()];
            return Ok(self.tin[prefix.index()] < tin && tin <= self.tout[prefix.index()]);
        }
        if candidate.depth <= target.depth {
            return Ok(false);
        }
        let mut dereferenced = false;
        while self[path].depth > target.depth {
            budget.charge(1)?;
            let Some((parent, step)) = self[path].projection else {
                return Ok(false);
            };
            dereferenced |= step.dereference();
            path = parent;
        }
        Ok(dereferenced && path == prefix)
    }

    pub(super) fn opaque_result(&mut self, value: ValueId) -> PathId {
        self.through.insert(Root::Value(value));
        self.intern(Place::Temporary(value))
    }

    pub(super) fn root_path(&self, root: Root) -> Option<PathId> {
        self.roots.get(&root).copied()
    }

    pub(super) fn borrowed(&self, root: Root) -> bool {
        self.borrowed.contains(&root)
    }

    pub(super) fn has_indirection_from(&self, root: Root) -> bool {
        self.through.contains(&root)
    }

    pub(super) fn existing(&self, place: Place) -> Option<PathId> {
        match place {
            Place::Local(id) => self.root_path(Root::Local(id)),
            Place::Static(def) => self.root_path(Root::Static(def)),
            Place::Temporary(id) => self.root_path(Root::Value(id)),
            Place::Projection(id) => Some(self.projections[id.index()]),
        }
    }

    pub(super) fn overlaps(
        &self,
        mut access: PathId,
        mut loan: PathId,
        shallow: bool,
        metadata: bool,
        budget: &mut Budget,
    ) -> Check<bool> {
        if self[access].root != self[loan].root {
            return Ok(false);
        }
        let mut access_step = None;
        let mut loan_step = None;
        let mut access_shared_field = false;
        let mut loan_deref = false;
        let mut loan_raw_deref = false;
        let mut disjoint = false;
        while access != loan {
            budget.charge(1)?;
            let a = &self[access];
            let b = &self[loan];
            if a.depth == b.depth {
                let a_step = a.projection.ok_or("missing left place projection")?.1;
                let b_step = b.projection.ok_or("missing right place projection")?.1;
                if matches!((a_step, b_step), (Step::UnionField(x), Step::UnionField(y)) if x != y)
                {
                    // Suffixes of different union members share storage when
                    // their prefixes can reach the same union, including via
                    // different dynamic indices.
                    disjoint = false;
                } else {
                    disjoint |= !selections_overlap(a_step, b_step);
                }
            }
            if a.depth >= b.depth {
                let (parent, step) = a.projection.ok_or("missing left place projection")?;
                access_shared_field |= step == Step::Deref(false)
                    && self[parent]
                        .projection
                        .is_some_and(|(_, slot)| matches!(slot, Step::Field(_) | Step::Tuple(_)));
                access = parent;
                access_step = Some(step);
            }
            if b.depth >= a.depth {
                let (parent, step) = b.projection.ok_or("missing right place projection")?;
                loan = parent;
                loan_step = Some(step);
                loan_deref |= step.dereference();
                loan_raw_deref |= matches!(step, Step::RawDeref(_));
            }
        }
        let overlap = match (access_step, loan_step) {
            // Storage reached through a raw pointer can outlive a rewrite of
            // its pointer slot. Capturing that slot borrows the pointer value.
            (None, step) => {
                !loan_raw_deref && (!shallow || !loan_deref) && (!metadata || step.is_none())
            }
            // A loan of the container covers the shared-reference slot,
            // not an access through a copy of its pointer. The dereference
            // projection checks the pointer-slot read separately.
            (_, None) => !access_shared_field,
            (Some(a), Some(b)) => selections_overlap(a, b),
        };
        Ok(overlap && !disjoint)
    }
}

impl std::ops::Index<PathId> for Places {
    type Output = Path;

    fn index(&self, id: PathId) -> &Path {
        &self.paths[id.index()]
    }
}

fn selections_overlap(left: Step, right: Step) -> bool {
    use Step::{Field, FromEnd, Index, Range, Subslice, Tuple};
    match (left, right) {
        (Index(a), Index(b)) => a == b,
        (Index(index), Range(start, end)) | (Range(start, end), Index(index)) => {
            (offset(start)..offset(end)).contains(&offset(index))
        }
        (Range(a, b), Range(c, d)) => offset(a) < offset(d) && offset(c) < offset(b),
        (Tuple(a), Tuple(b)) | (Field(a), Field(b)) | (FromEnd(a, _), FromEnd(b, _)) => a == b,
        (Index(i), FromEnd(tail, minimum)) | (FromEnd(tail, minimum), Index(i)) => {
            offset(i) >= u64::from(minimum.saturating_sub(tail))
        }
        (Index(index), Subslice(prefix, _)) | (Subslice(prefix, _), Index(index)) => {
            offset(index) >= u64::from(prefix)
        }
        (FromEnd(offset, _), Subslice(_, suffix)) | (Subslice(_, suffix), FromEnd(offset, _)) => {
            offset > suffix
        }
        _ => true,
    }
}
