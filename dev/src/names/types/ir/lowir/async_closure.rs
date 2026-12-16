use super::super::CallOperands;
use super::aggregates::FrameInput;
use super::{Address, Body, Builder, Lower, Shape, Ty, TypeId, UNIT, ValueId};

impl Lower<'_> {
    pub(super) fn lower_async_closure_method(
        &mut self,
        body: &Body,
        (id, result): (ValueId, TypeId),
        args: CallOperands,
        build: &mut Builder,
    ) -> Option<()> {
        let model = &self.source.model;
        let types = &self.source.types;
        let &[receiver, tuple] = model.call_operands(args) else {
            return None;
        };
        let closure = types.callable_leaf(model.value(body, receiver).ty);
        let Shape::Closure(closure, _, _, environment) = types.get(closure) else {
            return None;
        };
        let frame = types.revealed(result).unwrap_or(result);
        let Shape::Future(owner, ..) = types.get(frame) else {
            return None;
        };
        if owner.owner != closure.symbol() {
            return None;
        }
        let storage = types.frame_storage(result)?;
        let layout = self.object_layout(result)?;
        let mut captures = Vec::new();
        let mut field = 1;
        if environment != UNIT {
            captures.push((field, FrameInput::Value(receiver)));
            field += 1;
        }
        let tuple_type = model.value(body, tuple).ty;
        let Shape::Tuple(fields) = types.get(tuple_type) else {
            return None;
        };
        // The checked rust-call boundary moved the whole tuple. Its fields
        // become individual frame inputs in the authored parameter order.
        for (index, &member) in types.lists.get(fields).iter().enumerate() {
            if !types.has_frame_field(member) {
                continue;
            }
            if self.ty(member).0 != Ty::Void {
                let slot = self.objects[&tuple];
                let tuple_align = self.layouts.get(tuple_type).unwrap().align();
                let offset = self.layouts.tuple_offset(tuple_type, index as u32);
                let input = Address::slot(slot, tuple_align).offset(build, offset);
                captures.push((field, FrameInput::TupleField(input)));
            }
            field += 1;
        }
        let slot = build.object(layout.size, layout.align());
        self.objects.insert(id, slot);
        let target = Address::slot(slot, layout.align());
        self.initialize_dormant_frame(storage, captures.into_iter(), target, build);
        Some(())
    }
}
