// A Rust call with a hidden result can initialize a fresh binding or a
// field of a new object. A later assignment to an existing place must
// still finish evaluating the RHS before it overwrites that place.
use super::{
    Body, Builder, Instruction, Layout, LocalId, LocalRole, Lower, Memory, Operand, Place, Rvalue,
    Shape, Slot, Terminator, ValueId,
};

#[derive(Clone, Copy)]
pub(super) enum Destination {
    Unused,
    Other,
    Returned,
    Packed(super::Ty),
    Store(Place),
    Argument,
    Transfer,
    Receiver,
    Binding(LocalId),
    Join(LocalId),
    Field(ValueId, u32),
    Written,
}

impl Destination {
    fn record(&mut self, dest: Self) {
        *self = if matches!(self, Self::Unused) {
            dest
        } else {
            Self::Other
        };
    }
}

impl Lower<'_> {
    // Scan once for object destinations. Only a single
    // consumer may own its storage. Include implicit uses by cleanup and
    // projections, which need a separate address for the temporary.
    pub(super) fn plan_results(&mut self, body: &Body, returning: Destination) {
        use Destination::{Binding, Field, Other, Unused};
        let model = &self.source.model;
        let values = &model.values[body.values.indices()];
        let uses = &mut self.result_places;
        uses.resize(values.len(), Unused);
        let locals = model.locals(body);
        for local in locals {
            if let LocalRole::Temporary(Some(v)) = local.role {
                uses[v.index()] = Other;
            }
        }
        for projection in &model.projections[body.projections.indices()] {
            if let Place::Temporary(v) = projection.base {
                uses[v.index()] = Other;
            }
        }
        for block in model.blocks(body) {
            let mut fresh = None;
            let mut read = None;
            for stmt in model.statements(block) {
                match stmt.kind {
                    Instruction::Store(Place::Local(dst), v)
                        if fresh == Some(dst)
                            && matches!(
                                locals[dst.index()].role,
                                LocalRole::Binding { initialized: true }
                            )
                            && locals[dst.index()].ty == values[v.index()].ty =>
                    {
                        uses[v.index()].record(Binding(dst));
                    }
                    Instruction::Store(Place::Local(dst), v)
                        if matches!(locals[dst.index()].role, LocalRole::Merge)
                            && locals[dst.index()].ty == values[v.index()].ty =>
                    {
                        uses[v.index()].record(Destination::Join(dst));
                    }
                    Instruction::Store(place, v) => {
                        if read == Some(v) {
                            uses[v.index()].record(Destination::Store(place));
                        } else {
                            uses[v.index()] = Other;
                        }
                        if let Place::Temporary(input) = place {
                            uses[input.index()] = Other;
                        }
                    }
                    Instruction::BindView(_, Place::Temporary(v))
                    | Instruction::Probe(Place::Temporary(v))
                    | Instruction::ProbeValue(Place::Temporary(v))
                    | Instruction::Mention(Place::Temporary(v))
                    | Instruction::Validate(Place::Temporary(v))
                    | Instruction::CaptureInput(Place::Temporary(v))
                    | Instruction::EndTemporary(v)
                    | Instruction::EndBorrowedTemporary(v) => uses[v.index()] = Other,
                    _ => {}
                }
                // A store may read its source at the assignment only
                // when the intervening work just forms the destination.
                read = match stmt.kind {
                    Instruction::Eval(v) if matches!(values[v.index()].kind, Rvalue::Read(..)) => {
                        if read.is_some()
                            && matches!(
                                self.source.types.get(values[v.index()].ty),
                                Shape::Reference(..) | Shape::Pointer(..)
                            )
                        {
                            read
                        } else {
                            Some(v)
                        }
                    }
                    Instruction::Live(_)
                    | Instruction::Dead(_)
                    | Instruction::Project(_)
                    | Instruction::Select(_)
                    | Instruction::DropFlag(..) => read,
                    _ => None,
                };
                fresh = match stmt.kind {
                    Instruction::Live(local) => Some(local),
                    _ => None,
                };
            }
            match block.terminator {
                Terminator::Return(v)
                    if values[v.index()].ty == body.result
                        && (!matches!(returning, Destination::Packed(_))
                            || matches!(values[v.index()].kind, Rvalue::Read(..))) =>
                {
                    uses[v.index()].record(returning);
                }
                Terminator::Return(v) | Terminator::Yield(v, _) => uses[v.index()] = Other,
                _ => {}
            }
        }
        for (index, value) in values.iter().enumerate() {
            match value.kind {
                Rvalue::Aggregate(aggregate) => {
                    let fields = &model.aggregates[aggregate as usize].fields;
                    for &(member, input) in
                        &model.fields[fields.start as usize..fields.end as usize]
                    {
                        uses[input.index()].record(Field(ValueId::new(index), member));
                    }
                }
                Rvalue::Call { args, callee, .. } => {
                    uses[callee.index()] = Other;
                    for &arg in model.call_operands(args) {
                        uses[arg.index()].record(Destination::Argument);
                    }
                }
                Rvalue::Read(Place::Temporary(v), _) => {
                    uses[v.index()].record(Destination::Receiver);
                }
                Rvalue::Borrow(Place::Temporary(v), _)
                | Rvalue::VariantTest(Place::Temporary(v), _)
                | Rvalue::RangeTest(Place::Temporary(v), _)
                | Rvalue::SliceTest(Place::Temporary(v), ..)
                | Rvalue::Length(Place::Temporary(v))
                | Rvalue::TextTest(Place::Temporary(v), _)
                | Rvalue::Repeat(v)
                | Rvalue::Constrain(v)
                | Rvalue::Cast(_, v)
                | Rvalue::Reify(v)
                | Rvalue::InlineOutput(v, _)
                | Rvalue::Unary(_, v, _) => uses[v.index()] = Other,
                Rvalue::Binary(_, a, b) | Rvalue::CpuId(a, b) => {
                    uses[a.index()] = Other;
                    uses[b.index()] = Other;
                }
                Rvalue::DivideWide(args) => {
                    for arg in args {
                        uses[arg.index()] = Other;
                    }
                }
                Rvalue::InlineAssembly(..)
                | Rvalue::MemoryAssembly(..)
                | Rvalue::ScalarAssembly(..)
                | Rvalue::FloatAssembly(..)
                | Rvalue::MaskedAssembly(..)
                | Rvalue::StreamingStore(..)
                | Rvalue::StreamingLoad(..) => {
                    uses.fill(Other);
                    return;
                }
                _ => {}
            }
        }
        self.plan_transfers(body);
    }

    // An unborrowed, non-dropping binding that supplies every return
    // can occupy the caller's result storage throughout the procedure.
    // A read followed by a destructor or a different store must still
    // snapshot the value at the original evaluation point.
    pub(super) fn returned_binding(&mut self, body: &Body) -> Option<LocalId> {
        if body.deferred_locals || self.frame_saved.is_some() {
            return None;
        }
        self.plan_results(body, Destination::Returned);
        if self.source.types.storage_needs_drop(body.result) {
            return None;
        }
        let model = &self.source.model;
        let mut candidate = None;
        for block in model.blocks(body) {
            let Terminator::Return(value) = block.terminator else {
                continue;
            };
            let Rvalue::Read(Place::Local(local), _) = model.value(body, value).kind else {
                return None;
            };
            if !matches!(self.result_places[value.index()], Destination::Returned)
                || candidate.is_some_and(|old| old != local)
            {
                return None;
            }
            let last = model.statements(block).iter().rev().find(|stmt| {
                !matches!(
                    stmt.kind,
                    Instruction::EndStorage { .. }
                        | Instruction::Dead(_)
                        | Instruction::DropFlag(..)
                )
            });
            if !matches!(last?.kind, Instruction::Eval(id) if id == value) {
                return None;
            }
            candidate = Some(local);
        }
        let local = candidate?;
        let binding = &model.locals(body)[local.index()];
        if binding.ty != body.result
            || !matches!(binding.role, LocalRole::Binding { .. } | LocalRole::Merge)
        {
            return None;
        }
        for value in &model.values[body.values.indices()] {
            if let Rvalue::Borrow(place, _) = value.kind
                && model.place_root(body, place) == Some(Place::Local(local))
            {
                return None;
            }
        }
        Some(local)
    }

    pub(super) fn object_slot(
        &mut self,
        body: &Body,
        id: ValueId,
        layout: Layout,
        build: &mut Builder,
    ) -> Slot {
        if let Some(&slot) = self.objects.get(&id) {
            return slot;
        }
        let slot = if self.program.hosted()
            && layout.size > 16
            && let Some((base, offset)) = self.result_place(body, id, layout, build)
        {
            if offset == 0 {
                base
            } else {
                let address = build.memory_address(Memory::Slot(base));
                let offset = build.int(u128::from(offset));
                Slot::at(build.byte_index(address, offset))
            }
        } else {
            build.object(layout.size, layout.align())
        };
        self.objects.insert(id, slot);
        slot
    }

    pub(super) fn result_place(
        &mut self,
        body: &Body,
        id: ValueId,
        layout: Layout,
        build: &mut Builder,
    ) -> Option<(Slot, u64)> {
        use Destination::{Binding, Field, Returned, Written};
        if !self.program.hosted() || self.frame_saved.is_some() || body.deferred_locals {
            return None;
        }
        if self.result_places.is_empty() {
            self.plan_results(body, Destination::Other);
        }
        let target = self.result_places[id.index()];
        let ty = self.source.model.value(body, id).ty;
        if !matches!(target, Returned | Binding(_) | Field(..))
            || !matches!(target, Returned) && self.source.types.storage_needs_drop(ty)
        {
            return None;
        }
        let place = match target {
            Returned => {
                let slot = Slot::at(Operand::parameter(0));
                self.objects.insert(id, slot);
                (slot, 0)
            }
            Binding(local) => (self.slots[local.index()]?, 0),
            Field(owner, member) => {
                let parent = self.source.model.value(body, owner).ty;
                let outer = self.object_layout(parent)?;
                let types = &self.source.types;
                let aggregates = &self.source.aggregates;
                let offset = match types.get(parent) {
                    Shape::Tuple(fields)
                        if types.lists.get(fields).get(member as usize) == Some(&ty) =>
                    {
                        self.layouts.tuple_offset(parent, member)
                    }
                    Shape::Array(elem, _) if elem == ty => {
                        layout.size.checked_mul(u64::from(member))?
                    }
                    Shape::Aggregate(_, def, ..) => {
                        let nominal = &aggregates.nominals[def as usize];
                        if nominal.is_union
                            || outer.vector()
                            || nominal.projected_fields && !aggregates.has_applied_fields(parent)
                            || aggregates.field_type(parent, member) != ty
                        {
                            return None;
                        }
                        self.layouts.field_offset(parent, member)
                    }
                    _ => return None,
                };
                // A packed product can require a weaker alignment than
                // the writer expects even when the field is at offset 0.
                if layout.align() > outer.align()
                    || !offset.is_multiple_of(u64::from(layout.align()))
                    || offset.checked_add(layout.size)? > outer.size
                {
                    return None;
                }
                // A product that is itself returned or initializes a
                // binding already has a home. Only take the address of
                // its field after selecting the enclosing storage.
                let dest = self.result_places[owner.index()];
                let reserved = if outer.size > 16 {
                    match dest {
                        Returned => Some(Slot::at(Operand::parameter(0))),
                        Binding(local) if !types.storage_needs_drop(parent) => {
                            self.slots[local.index()]
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                let slot = *self.objects.entry(owner).or_insert_with(|| {
                    reserved.unwrap_or_else(|| build.object(outer.size, outer.align()))
                });
                if reserved.is_some() {
                    self.result_places[owner.index()] = Written;
                }
                (slot, offset)
            }
            _ => return None,
        };
        self.result_places[id.index()] = Written;
        Some(place)
    }
}
