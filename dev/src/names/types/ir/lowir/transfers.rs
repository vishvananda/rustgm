//! Ownership of object arguments and read snapshots in a whole Rust graph.
use std::num::NonZeroU32;

use super::result_places::Destination;
use super::{
    Address, BlockId, Body, Instruction, Layout, LocalId, LocalRole, Lower, Memory, Place,
    ProjectionKind, Rvalue, Shape, Slot, ValueId,
};

#[derive(Default)]
struct LocalUse {
    read: Option<ValueId>,
    blocked: bool,
    initialized: Option<BlockId>,
    pending: Option<BlockId>,
    handed_over: bool,
    last_store: Option<NonZeroU32>,
    read_at: Option<NonZeroU32>,
}

impl Lower<'_> {
    // The callee can mutate its by-value argument. A dedicated value
    // slot with a single consumer is already a private copy. Materialize
    // another snapshot if a view, spill or later use also needs its bytes.
    pub(super) fn owned_argument(
        &mut self,
        body: &Body,
        input: ValueId,
        slot: Slot,
        build: &mut super::Builder,
    ) -> Slot {
        if !self.program.hosted() {
            return slot;
        }
        if self.result_places.is_empty() && self.frame_saved.is_none() && !body.deferred_locals {
            self.plan_results(body, Destination::Other);
        }
        let value = self.source.model.value(body, input);
        if matches!(
            self.result_places.get(input.index()),
            Some(Destination::Argument | Destination::Transfer)
        ) && !matches!(value.kind, Rvalue::Constrain(_))
        {
            return slot;
        }
        let Some(layout) = self.object_layout(value.ty) else {
            return slot;
        };
        let private = build.object(layout.size, layout.align());
        build.copy_object(
            layout.size,
            layout.align(),
            Memory::Slot(slot),
            Memory::Slot(private),
        );
        private
    }

    // A join used only to initialize another binding can occupy
    // that binding's slot. Work outwards first so nested joins can
    // all use the same object without walking chains of predecessors.
    pub(super) fn reserve_joins(
        &mut self,
        body: &Body,
        returned: Option<LocalId>,
        build: &mut super::Builder,
    ) {
        let locals = self.source.model.locals(body);
        if self.result_places.is_empty()
            && locals.iter().any(|l| {
                matches!(l.role, LocalRole::Merge)
                    && self
                        .object_layout(l.ty)
                        .is_some_and(|layout| layout.size > 16)
            })
        {
            self.plan_results(body, Destination::Other);
        }
        for &(from, to) in self.merge_homes.iter().rev() {
            let Some(layout) = self.object_layout(locals[from.index()].ty) else {
                continue;
            };
            if self.slots[from.index()].is_some() {
                continue;
            }
            let slot = *self.slots[to.index()].get_or_insert_with(|| {
                if returned == Some(to) {
                    Slot::at(super::Operand::parameter(0))
                } else {
                    build.object(layout.size, layout.align())
                }
            });
            self.slots[from.index()] = Some(slot);
        }
    }

    // Forward a final whole-local read to a call. A single syntactic
    // use can be executed repeatedly in a loop. Require initialization,
    // read and call in one block and revoke the read on reassignment.
    pub(super) fn plan_transfers(&mut self, body: &Body) {
        let model = &self.source.model;
        let values = &model.values[body.values.indices()];
        let bindings = model.locals(body);
        let candidate = |index: usize| {
            let Rvalue::Read(Place::Local(l), _) = values[index].kind else {
                return false;
            };
            (matches!(self.result_places[index], Destination::Argument)
                || matches!(bindings[l.index()].role, LocalRole::Merge))
                && self
                    .object_layout(values[index].ty)
                    .is_some_and(|layout| layout.size > 16)
        };
        if !values.iter().enumerate().any(|(index, _)| candidate(index)) {
            return;
        }
        let blocks = model.blocks(body);
        let reentered = blocks.iter().any(|block| {
            block
                .terminator
                .successors()
                .into_iter()
                .flatten()
                .any(|id| id.index() == 0)
        });
        let mut locals: Vec<_> = bindings
            .iter()
            .map(|local| {
                let mut state = LocalUse::default();
                match local.role {
                    LocalRole::Parameter(_) if !reentered => {
                        state.initialized = Some(BlockId::new(0));
                    }
                    LocalRole::Binding { .. } | LocalRole::Merge => {}
                    _ => state.blocked = true,
                }
                state
            })
            .collect();
        for projection in &model.projections[body.projections.indices()] {
            if let Place::Local(id) = projection.base {
                locals[id.index()].blocked = true;
            }
        }
        for (idx, value) in values.iter().enumerate() {
            match value.kind {
                Rvalue::Read(Place::Local(id), _) => {
                    let state = &mut locals[id.index()];
                    if state.read.is_some() || !candidate(idx) {
                        state.blocked = true;
                    } else {
                        state.read = Some(ValueId::new(idx));
                    }
                }
                Rvalue::Borrow(Place::Local(id), _)
                | Rvalue::VariantTest(Place::Local(id), _)
                | Rvalue::RangeTest(Place::Local(id), _)
                | Rvalue::SliceTest(Place::Local(id), ..)
                | Rvalue::Length(Place::Local(id))
                | Rvalue::TextTest(Place::Local(id), _) => locals[id.index()].blocked = true,
                _ => {}
            }
        }
        for (block_index, block) in blocks.iter().enumerate() {
            let block_id = BlockId::new(block_index);
            for (position, stmt) in model.statements(block).iter().enumerate() {
                let at = crate::arena_index::slot(block.statements.start as usize + position);
                match stmt.kind {
                    Instruction::BindView(_, Place::Local(l))
                    | Instruction::CaptureInput(Place::Local(l)) => {
                        locals[l.index()].blocked = true;
                    }
                    Instruction::Store(Place::Local(l), _) => {
                        let state = &mut locals[l.index()];
                        state.last_store = state.last_store.max(Some(at));
                        state.initialized = Some(block_id);
                        state.pending = None;
                    }
                    Instruction::Eval(id) => match values[id.index()].kind {
                        Rvalue::Read(Place::Local(l), _) => {
                            let state = &mut locals[l.index()];
                            state.read_at = Some(at);
                            if state.read == Some(id) && state.initialized == Some(block_id) {
                                state.pending = Some(block_id);
                            }
                        }
                        Rvalue::Call { args, .. } => {
                            for &arg in model.call_operands(args) {
                                if let Rvalue::Read(Place::Local(l), _) = values[arg.index()].kind {
                                    let state = &mut locals[l.index()];
                                    if state.pending == Some(block_id) && state.read == Some(arg) {
                                        state.handed_over = true;
                                    }
                                }
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
        // A join has only its arm stores and one whole read. Never
        // overlap a stored object with a projection, a previous value
        // needed for cleanup, or the storage of a loop-carried update.
        let fresh = |local: LocalId| {
            let state = &locals[local.index()];
            !state.blocked
                && state.read.is_some()
                && state.last_store.is_some()
                && state.last_store < state.read_at
                && !self
                    .source
                    .types
                    .storage_needs_drop(bindings[local.index()].ty)
        };
        for (value, dest) in values.iter().zip(&mut self.result_places) {
            if matches!(dest, Destination::Argument)
                && let Rvalue::Read(Place::Local(l), _) = value.kind
                && locals[l.index()].handed_over
                && !locals[l.index()].blocked
            {
                *dest = Destination::Transfer;
            }
            if let Destination::Join(l) = *dest
                && fresh(l)
            {
                *dest = Destination::Binding(l);
            }
            if let Destination::Binding(to) = *dest
                && let Rvalue::Read(Place::Local(from), _) = value.kind
                && matches!(bindings[from.index()].role, LocalRole::Merge)
                && bindings[from.index()].ty == value.ty
                && fresh(from)
            {
                self.merge_homes.push((from, to));
            }
        }
    }

    // A field of a union or a partially overlapping raw range needs the
    // temporary. For siblings prove disjointness from byte offsets, and
    // for pointees require independent reference arguments.
    fn disjoint_store(&self, body: &Body, source: Place, target: Place, layout: Layout) -> bool {
        let model = &self.source.model;
        let (Place::Projection(a), Place::Projection(b)) = (source, target) else {
            return false;
        };
        let a = model.projection(body, a);
        let b = model.projection(body, b);
        match (a.kind, b.kind) {
            (
                ProjectionKind::Field { owner: left, .. },
                ProjectionKind::Field { owner: right, .. },
            ) if left == right && a.base == b.base && matches!(a.base, Place::Local(_)) => {
                let Some((from, to)) = self
                    .projection_offset(a.kind)
                    .zip(self.projection_offset(b.kind))
                else {
                    return false;
                };
                from.abs_diff(to) >= layout.size
            }
            (
                ProjectionKind::Dereference { raw: false, .. },
                ProjectionKind::Dereference { raw: false, .. },
            ) => {
                let argument = |place, mutable| {
                    let Place::Local(id) = place else { return None };
                    let local = &model.locals(body)[id.index()];
                    if matches!(local.role, LocalRole::Parameter(_))
                        && !local.assigned
                        && matches!(self.source.types.get(local.ty), Shape::Reference(m,..) if m==mutable)
                    {
                        Some(id)
                    } else {
                        None
                    }
                };
                argument(a.base, false)
                    .zip(argument(b.base, true))
                    .is_some_and(|(x, y)| x != y)
            }
            _ => false,
        }
    }

    pub(super) fn forward_read(
        &mut self,
        body: &Body,
        id: ValueId,
        place: Place,
        layout: Layout,
        source: Address,
    ) -> bool {
        if !self.program.hosted()
            || layout.size <= 16
            || source.align < layout.align()
            || self.frame_saved.is_some()
            || body.deferred_locals
        {
            return false;
        }
        if self.result_places.is_empty() {
            self.plan_results(body, Destination::Other);
        }
        match self.result_places[id.index()] {
            Destination::Transfer => {}
            // Reading an unborrowed temporary as a by-value receiver
            // transfers the object the expression just built.
            Destination::Argument
                if matches!(place, Place::Temporary(v)
                if matches!(self.result_places[v.index()], Destination::Receiver)
                    && matches!(self.source.model.value(body, v).kind, Rvalue::Call {..} | Rvalue::Aggregate(_))
                    && !self.source.types.storage_needs_drop(self.source.model.value(body, v).ty)) =>
                {}
            Destination::Store(target) if self.disjoint_store(body, place, target, layout) => {}
            _ => return false,
        }
        let slot = match source.memory {
            Memory::Slot(slot) => slot,
            Memory::Pointer(pointer) => Slot::at(pointer),
            Memory::Global(_) => return false,
        };
        self.objects.insert(id, slot);
        true
    }
}
