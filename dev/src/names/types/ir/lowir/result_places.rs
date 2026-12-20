// A Rust call with a hidden result can initialize a fresh binding or a
// field of a new object. A later assignment to an existing place must
// still finish evaluating the RHS before it overwrites that place.
use super::{
    Body, Builder, Instruction, Layout, LocalId, LocalRole, Lower, Place, Rvalue, Shape, Slot,
    Terminator, ValueId,
};

#[derive(Clone, Copy)]
pub(super) enum Destination {
    Unused,
    Other,
    Binding(LocalId),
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
    // Scan once, lazily on the first indirect result. Only a single
    // consumer may own its storage. Include implicit uses by cleanup and
    // projections, which need a separate address for the temporary.
    fn plan_results(&mut self, body: &Body) {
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
                    Instruction::Store(place, v) => {
                        uses[v.index()] = Other;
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
                fresh = match stmt.kind {
                    Instruction::Live(local) => Some(local),
                    _ => None,
                };
            }
            if let Terminator::Return(v) | Terminator::Yield(v, _) = block.terminator {
                uses[v.index()] = Other;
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
                        uses[arg.index()] = Other;
                    }
                }
                Rvalue::Read(Place::Temporary(v), _)
                | Rvalue::Borrow(Place::Temporary(v), _)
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
    }

    pub(super) fn result_place(
        &mut self,
        body: &Body,
        id: ValueId,
        layout: Layout,
        build: &mut Builder,
    ) -> Option<(Slot, u64)> {
        use Destination::{Binding, Field, Written};
        if !self.program.hosted() || self.frame_saved.is_some() || body.deferred_locals {
            return None;
        }
        if self.result_places.is_empty() {
            self.plan_results(body);
        }
        let target = self.result_places[id.index()];
        let ty = self.source.model.value(body, id).ty;
        if !matches!(target, Binding(_) | Field(..)) || self.source.types.storage_needs_drop(ty) {
            return None;
        }
        let place = match target {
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
                        if nominal.is_enum
                            || nominal.is_union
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
                let slot = *self
                    .objects
                    .entry(owner)
                    .or_insert_with(|| build.object(outer.size, outer.align()));
                (slot, offset)
            }
            _ => return None,
        };
        self.result_places[id.index()] = Written;
        Some(place)
    }
}
