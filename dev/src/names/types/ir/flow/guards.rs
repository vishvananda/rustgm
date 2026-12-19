use super::Predecessors;
use crate::fasthash::HashMap;
use crate::names::types::ir::table_index;
use std::ops::Range;

use super::super::super::{aggregates::Aggregates, store::Shape};
use super::super::loans::{BorrowedGuards, Context};
use super::super::{LocalRole, ProjectionKind};
use super::{
    Access, Bits, BlockId, Body, Budget, Instruction, Issue, MAX_STEPS, Model, Paths, Place,
    ReadKind, Rvalue, TypeResult, Types, ValueId,
};

#[derive(Default)]
pub(super) struct Protection {
    predecessors: Predecessors,
    starts: Vec<Option<(BlockId, u32)>>,
    uses: Vec<(u32, BlockId, u32)>,
    pending: Vec<(BlockId, u32)>,
    visited: Vec<(u32, u32)>,
    tests: HashMap<Range<u32>, Vec<Bits>>,
    bindings: Vec<Bits>,
    empties: Vec<Bits>,
    packing: Vec<u32>,
    borrowed: BorrowedGuards,
    pub(super) alias_issue: Option<Issue>,
}

impl Protection {
    #[expect(
        clippy::too_many_arguments,
        reason = "guard analysis combines the immutable body and type tables with the independently mutable path and borrow analyses"
    )]
    pub(super) fn verify(
        &mut self,
        model: &Model,
        types: &Types,
        aggregates: &Aggregates,
        body: &Body,
        paths: &Paths,
        borrow_guards: bool,
        mut align: impl FnMut(super::super::TypeId) -> TypeResult<u32>,
    ) -> Result<TypeResult<Option<(u32, Issue)>>, &'static str> {
        let blocks = model.blocks(body);
        let context = Context {
            types,
            aggregates,
            model,
            body,
        };
        self.borrowed.start(&context, borrow_guards);
        self.alias_issue = None;
        let guards = model.guard_range(body);
        let first_guard = table_index(guards.start)?;
        self.starts.clear();
        self.starts.resize(guards.len(), None);
        self.uses.clear();
        let mut first = None;
        self.packing.clear();
        if model.guards[guards]
            .iter()
            .any(|guard| !guard.views.is_empty())
        {
            self.collect_packing(model, types, aggregates, body);
        }
        for (index, block) in blocks.iter().enumerate() {
            let id = BlockId::new(index);
            for (offset, statement) in model.statements(block).iter().enumerate() {
                let position = block.statements.start + table_index(offset)?;
                match statement.kind {
                    Instruction::GuardStart(guard) => {
                        self.starts[(guard - first_guard) as usize] = Some((id, position));
                    }
                    Instruction::GuardEnd(guard) => {
                        self.uses.push((guard, id, position));
                    }
                    Instruction::GuardUse(view) => {
                        let guard = model.guard_views[view as usize].guard;
                        self.uses.push((guard, id, position));
                    }
                    Instruction::Eval(value) if borrow_guards => {
                        if let Some(guard) = guard_read(model, body, value) {
                            self.uses.push((guard, id, position));
                        }
                    }
                    Instruction::BindView(local, place) => {
                        let local = &model.locals(body)[local.index()];
                        let LocalRole::GuardView(view) = local.role else {
                            unreachable!()
                        };
                        let ty = if model.guard_views[view as usize].by_ref
                            && let Shape::Reference(_, _, referent) = types.get(local.ty)
                        {
                            referent
                        } else {
                            local.ty
                        };
                        let packing = self.packing(place);
                        if packing == u32::MAX {
                            continue;
                        }
                        let alignment = match align(ty) {
                            Ok(alignment) => alignment,
                            Err(issue) => return Ok(Err(issue)),
                        };
                        if alignment > packing {
                            report(
                                &mut first,
                                body,
                                position,
                                statement.source,
                                "guard binding would reference an unaligned packed field",
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut predecessor_graph_ready = false;
        self.tests.clear();
        self.uses.sort_unstable_by_key(|&(guard, _, _)| guard);
        let mut uses = self.uses.as_slice();
        let mut budget = Budget(MAX_STEPS);
        let mut alias_issue = None;
        while let Some(&(guard, _, _)) = uses.first() {
            let count = uses.partition_point(|&(id, _, _)| id == guard);
            let (current, remaining) = uses.split_at(count);
            uses = remaining;
            let Some(entry) = self.starts[(guard - first_guard) as usize] else {
                continue;
            };
            let facts = &model.guards[guard as usize];
            let tests = self.tests.entry(facts.tests.clone()).or_insert_with(|| {
                let mut tests: Vec<_> = model.guard_tests
                    [facts.tests.start as usize..facts.tests.end as usize]
                    .iter()
                    .filter_map(|&place| access(paths, place))
                    .map(|access| Bits::one(access.bits.start))
                    .collect();
                merge(&mut tests);
                tests
            });
            self.bindings.clear();
            self.empties.clear();
            for &place in
                &model.guard_bindings[facts.bindings.start as usize..facts.bindings.end as usize]
            {
                if let Some(binding) = access(paths, place) {
                    self.bindings.push(binding.bits);
                    if binding.empty {
                        self.empties.push(binding.bits);
                    }
                }
            }
            if tests.is_empty() && self.bindings.is_empty() && !self.borrowed.active() {
                continue;
            }
            if !predecessor_graph_ready {
                self.predecessors.collect(blocks, borrow_guards);
                self.visited.clear();
                self.visited.resize(blocks.len(), (0, 0));
                predecessor_graph_ready = true;
            }
            merge(&mut self.bindings);
            merge(&mut self.empties);
            self.pending.extend(
                current
                    .iter()
                    .map(|&(_, block, position)| (block, position)),
            );
            while let Some((id, limit)) = self.pending.pop() {
                budget.charge(1)?;
                let block = &blocks[id.index()];
                let (epoch, scanned) = &mut self.visited[id.index()];
                let begin = if *epoch == guard + 1 {
                    if limit <= *scanned {
                        continue;
                    }
                    *scanned
                } else if id == entry.0 && block.statements.contains(&entry.1) {
                    entry.1 + 1
                } else {
                    block.statements.start
                };
                if limit < begin {
                    continue;
                }
                let new = *epoch != guard + 1;
                *epoch = guard + 1;
                *scanned = limit;
                budget.charge((limit - begin) as usize)?;
                for position in begin..limit {
                    let statement = &model.statements[position as usize];
                    let protected = |place| {
                        access(paths, place).is_some_and(|access| {
                            overlaps(tests, access.bits) || overlaps(&self.bindings, access.bits)
                        })
                    };
                    // A mutable borrow modifies its place as a store does,
                    // whether written or taken for a receiver or a capture.
                    let conflict = match statement.kind {
                        Instruction::Store(place, _) => protected(place),
                        Instruction::Eval(value) => match model.value(body, value).kind {
                            Rvalue::Borrow(place, kind) if kind.mutable() => protected(place),
                            Rvalue::Read(place, ReadKind::Move) if !self.empties.is_empty() => {
                                access(paths, place).is_some_and(|access| {
                                    !access.empty && overlaps(&self.empties, access.bits)
                                })
                            }
                            _ => false,
                        },
                        _ => false,
                    };
                    let modifies_borrowed = match statement.kind {
                        Instruction::Store(place, _) => Some(place),
                        Instruction::Eval(value) if self.borrowed.active() => {
                            match model.value(body, value).kind {
                                Rvalue::Borrow(place, kind) if kind.mutable() => Some(place),
                                Rvalue::Read(place, ReadKind::Move) => Some(place),
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    if conflict {
                        report(
                            &mut first,
                            body,
                            position,
                            statement.source,
                            "cannot modify a place protected by a live match guard",
                        );
                    } else if let Some(place) = modifies_borrowed
                        && self.borrowed.modifies(
                            &context,
                            place,
                            (id, position),
                            entry,
                            &model.guard_tests
                                [facts.tests.start as usize..facts.tests.end as usize],
                            &model.guard_bindings
                                [facts.bindings.start as usize..facts.bindings.end as usize],
                        )?
                    {
                        report(
                            &mut alias_issue,
                            body,
                            position,
                            statement.source,
                            "cannot modify a place protected by a live match guard",
                        );
                    }
                }
                if new && !(id == entry.0 && block.statements.contains(&entry.1)) {
                    self.pending.extend(
                        self.predecessors
                            .get(id)
                            .iter()
                            .map(|&id| (id, blocks[id.index()].statements.end)),
                    );
                }
            }
        }
        self.alias_issue = alias_issue.map(|(_, issue)| issue);
        Ok(Ok(first))
    }

    fn collect_packing(
        &mut self,
        model: &Model,
        types: &Types,
        aggregates: &Aggregates,
        body: &Body,
    ) {
        for projection in &model.projections[body.projections.indices()] {
            let base = match projection.kind {
                ProjectionKind::Dereference { .. } | ProjectionKind::OwnedDeref { .. } => u32::MAX,
                _ => self.packing(projection.base),
            };
            let pack = match projection.kind {
                ProjectionKind::Field { owner, .. }
                    if let Shape::Aggregate(_, id, _, _) = types.get(owner) =>
                {
                    match aggregates.nominals[id as usize].repr.packed {
                        0 => u32::MAX,
                        pack => pack,
                    }
                }
                _ => u32::MAX,
            };
            self.packing.push(pack.min(base));
        }
    }

    fn packing(&self, place: Place) -> u32 {
        match place {
            Place::Projection(id) => self.packing[id.index()],
            _ => u32::MAX,
        }
    }
}

fn guard_read(model: &Model, body: &Body, value: ValueId) -> Option<u32> {
    let kind = model.value(body, value).kind;
    let (Rvalue::Borrow(Place::Local(local), _) | Rvalue::Read(Place::Local(local), _)) = kind
    else {
        return None;
    };
    let LocalRole::GuardView(view) = model.locals(body)[local.index()].role else {
        return None;
    };
    let view = &model.guard_views[view as usize];
    (matches!(kind, Rvalue::Read(..)) || !view.by_ref).then_some(view.guard)
}

fn access(paths: &Paths, place: Place) -> Option<Access> {
    match paths.resolve_view(place) {
        Place::Projection(id) => paths.projection(id).copied(),
        place => paths.span(paths.root(place)?).map(Access::whole),
    }
}

fn merge(spans: &mut Vec<Bits>) {
    spans.sort_unstable_by_key(|span| span.start);
    let mut next = 0;
    for index in 0..spans.len() {
        let span = spans[index];
        if next > 0 && spans[next - 1].end >= span.start {
            spans[next - 1].end = spans[next - 1].end.max(span.end);
        } else {
            spans[next] = span;
            next += 1;
        }
    }
    spans.truncate(next);
}

fn overlaps(spans: &[Bits], other: Bits) -> bool {
    let after = spans.partition_point(|span| span.start < other.end);
    after > 0 && spans[after - 1].end > other.start
}

fn report(
    first: &mut Option<(u32, Issue)>,
    body: &Body,
    position: u32,
    source: super::super::NodeId,
    message: &'static str,
) {
    if first
        .as_ref()
        .is_none_or(|&(previous, _)| position < previous)
    {
        *first = Some((
            position,
            Issue {
                site: body.source.child(source),
                message,
                moved: None,
            },
        ));
    }
}
