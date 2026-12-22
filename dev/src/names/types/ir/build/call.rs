use super::{
    AdjustmentPath, AggregateOp, BorrowKind, Builder, CallArgs, Children, NEVER, NodeId, Operation,
    Place, ProjectionKind, Rvalue, Shape, Syntax, Task, Terminator, TypeId, UNIT, UnaryOp, ValueId,
};
use crate::names::types::ir::build::BuildResult;
use crate::source::output_index;

impl Builder<'_> {
    pub(super) fn begin_method_call(
        &mut self,
        source: NodeId,
        receiver: NodeId,
        children: Children,
    ) {
        let Some(selection) = self
            .typed
            .associated
            .calls
            .get(&self.body.source.child(source))
        else {
            self.push(Task::Eval(receiver));
            return;
        };
        let ty = self.specialize(selection.callable);
        let Shape::Item(method, ..) = self.typed.types.get(ty) else {
            unreachable!()
        };
        let callee = self.eval(source, ty, Rvalue::Function(method));
        self.push(Task::MethodReceiver {
            source,
            receiver,
            children,
            callee,
        });
        if self
            .captured_adjustment(source, AdjustmentPath::Receiver)
            .is_none()
        {
            self.push(Task::EvalPlace(receiver));
        }
    }

    pub(super) fn method_receiver(
        &mut self,
        source: NodeId,
        receiver: NodeId,
        children: Children,
        callee: ValueId,
    ) -> BuildResult<()> {
        let site = self.body.source.child(source);
        let selection = self.typed.associated.calls[&site];
        if self.place.is_none()
            && self
                .captured_adjustment(source, AdjustmentPath::Receiver)
                .is_none()
        {
            return Ok(());
        }
        let operation = self.operation(source);
        let operand = self.ty(receiver);
        let dereferences = selection.dereferences;
        let (place, mut ty) = if let Operation::MethodDeref(_, first, count) = operation {
            let target = self.overloaded_deref_chain(source, operand, first..first + count)?;
            self.dereference_place(source, target, dereferences)?
        } else {
            self.receiver_place(source, operand, dereferences)?
        };
        self.place = None;
        let expected = self.specialize(selection.receiver);
        let value = if let Some(borrow) = selection.borrow {
            let borrow = self
                .typed
                .associated
                .wide_receiver_borrows
                .get(&site)
                .copied()
                .unwrap_or(borrow);
            ty = self.specialize(borrow);
            let mutable = matches!(self.typed.types.get(ty), Shape::Reference(true, ..));
            let value = self.eval(
                source,
                ty,
                Rvalue::Borrow(place, BorrowKind::receiver(mutable)),
            );
            if mutable && self.typed.loan_profile {
                self.scratch.implicit_mutable.insert(value);
            }
            value
        } else if self.instance.is_some()
            && matches!(self.typed.types.get(ty), Shape::Reference(_, _, subject)
                if matches!(self.typed.types.get(subject), Shape::Object(..)))
            && matches!(self.typed.types.get(selection.receiver), Shape::Reference(_, _, subject)
                if matches!(self.typed.types.get(subject), Shape::Parameter(..) | Shape::Projection(..)))
        {
            // Specialization can give a generic reference a vtable. Reborrow
            // both pointer words from its receiver place for the virtual call.
            let place = self.project(source, place, ty);
            ty = expected;
            let mutable = matches!(self.typed.types.get(ty), Shape::Reference(true, ..));
            self.eval(
                source,
                ty,
                Rvalue::Borrow(place, BorrowKind::receiver(mutable)),
            )
        } else {
            self.read(source, ty, place)
        };
        if expected != ty {
            self.eval(source, expected, Rvalue::Constrain(value));
        }
        let base = self.scratch.arguments.len();
        let (signature, _, _) = operation.call();
        self.call_args(&CallArgs {
            source,
            children,
            operator_rhs: None,
            index_result: false,
            borrowed_rhs: false,
            next: 0,
            callee: Some(callee),
            base,
            signature,
            adapted_receiver: false,
        })?;
        Ok(())
    }

    pub(super) fn begin_call(&mut self, source: NodeId, callee: NodeId, children: Children) {
        let operation = self.operation(source);
        let (signature, borrow, dereferences) = operation.call();
        let site = self.body.source.child(source);
        let adapted = self.instance.map_or_else(
            || {
                self.typed
                    .opaque_call_adapters
                    .as_ref()
                    .and_then(|calls| calls.get(&site).copied())
            },
            |instance| instance.capture_call(site),
        );
        self.push(Task::CallArgs(CallArgs {
            source,
            children,
            operator_rhs: None,
            index_result: false,
            borrowed_rhs: false,
            next: 0,
            callee: None,
            base: self.scratch.arguments.len(),
            signature: adapted.unwrap_or(signature),
            adapted_receiver: adapted.is_some(),
        }));
        if borrow.is_some() || dereferences != 0 || operation.call_deref_chain().is_some() {
            self.push(Task::CallOperand(source, callee, borrow, dereferences));
            if self
                .captured_adjustment(source, AdjustmentPath::Receiver)
                .is_none()
            {
                self.push(Task::EvalPlace(callee));
            }
        } else {
            self.push(Task::Eval(callee));
        }
    }

    pub(super) fn call_args(&mut self, args: &CallArgs) -> BuildResult<()> {
        let CallArgs {
            source,
            children,
            operator_rhs,
            index_result,
            borrowed_rhs,
            mut next,
            callee,
            base,
            signature,
            adapted_receiver,
        } = *args;
        let Some(value) = self.value else {
            if !self.scratch.pending_transfers.is_empty() {
                if let Some(callee) = callee {
                    self.finish_transfer(source, callee, false);
                }
                for index in base..self.scratch.arguments.len() {
                    let value = self.scratch.arguments[index];
                    self.finish_transfer(source, value, false);
                }
            }
            self.scratch.arguments.truncate(base);
            return Ok(());
        };
        let argument = callee.map(|_| value);
        let callee = if let Some(callee) = callee {
            self.scratch.arguments.push(value);
            callee
        } else {
            value
        };
        while let Some(arg) = match operator_rhs {
            Some(rhs) => (next == 0).then_some(rhs),
            None => self.arena.child_at(children, next),
        } {
            next += 1;
            if self.active(arg) {
                self.hold_for_transfer(source, argument.unwrap_or(callee));
                self.push(Task::CallArgs(CallArgs {
                    next,
                    callee: Some(callee),
                    ..*args
                }));
                if borrowed_rhs {
                    let Shape::Function { parameters, .. } = self.typed.types.get(signature) else {
                        unreachable!()
                    };
                    let borrow = self.typed.types.lists.get(parameters)[1];
                    self.schedule_comparison_operand(arg, borrow);
                } else {
                    self.push(Task::Eval(arg));
                }
                return Ok(());
            }
        }
        let start = output_index(self.model.arguments.len())?;
        let callee_ty = self.model.value(&self.body, callee).ty;
        let types = &self.typed.types;
        // A generic template can already see the closure behind an
        // opaque callable. Its bound call still has the written signature.
        // Specialization adds the receiver to both the signature and
        // operands. Inserting it here would displace the last argument
        // when a client decodes the template using its parameter count.
        let captured = adapted_receiver
            || (self.typed.closure_environments.is_some() || self.typed.opaque_returns.is_some())
                && types.captured_callable(callee_ty)
                && !self
                    .typed
                    .bound_call_receivers
                    .as_ref()
                    .is_some_and(|calls| calls.contains_key(&self.body.source.child(source)));
        if captured {
            self.model.arguments.push(callee);
        }
        self.model
            .arguments
            .extend_from_slice(&self.scratch.arguments[base..]);
        self.scratch.arguments.truncate(base);

        let original = if index_result {
            let Shape::Function { result, .. } = types.get(signature) else {
                unreachable!()
            };
            result
        } else {
            self.template_ty(source)
        };
        let ty = self.specialize(original);
        let storage = types.revealed(ty).unwrap_or(ty);
        if let Some(owner) = self.typed.async_closure_owner(storage) {
            if self.async_closure_callee(callee_ty, owner) {
                self.construct_async_closure_future(source, (ty, callee), start, captured)?;
                return Ok(());
            }
            if let Shape::Item(method, ..) = types.get(callee_ty)
                && self
                    .typed
                    .async_closure_call_method(self.graph, method)
                    .is_some()
            {
                self.construct_async_closure_method(source, (ty, storage), start, owner)?;
                return Ok(());
            }
        }
        let symbolic_result = ty != original
            && matches!(
                self.typed.types.get(original),
                Shape::Parameter(..) | Shape::Projection(..)
            );
        let operands = super::super::CallOperands::new(
            &mut self.model.large_calls,
            start,
            output_index(self.model.arguments.len())? - start,
        )?;
        let can_unwind = self.model.native_calls && self.can_unwind_call(signature);
        if can_unwind {
            self.transfer_call_inputs(source, callee, start as usize + usize::from(captured));
        }
        let call = self.eval(
            source,
            ty,
            Rvalue::Call {
                signature,
                callee,
                args: operands,
                symbolic_result,
                // A by-value unary operator consumes its operand just as a
                // binary operator does. A reference returned by a call is
                // already a value, even though there is no right operand.
                forward_call_arguments: !index_result
                    && (operator_rhs.is_some()
                        || matches!(
                            self.syntax(source),
                            Syntax::Unary(UnaryOp::Negate | UnaryOp::Not, _)
                        )),
                index_result,
            },
        );
        if !can_unwind {
            self.transfer_call_inputs(source, callee, start as usize + usize::from(captured));
        }
        if !self.scratch.implicit_mutable.is_empty() {
            if let Some(rhs) = operator_rhs
                && let Syntax::Binary(_, left, _) = self.syntax(source)
            {
                self.reserve_argument(left, start as usize, call);
                self.reserve_argument(rhs, start as usize + 1, call);
            } else {
                self.reserve_arguments(source, children, start + u32::from(captured), call);
            }
        }
        if self.typed.loan_profile {
            self.argument_temporaries(callee, start);
        }
        if ty == NEVER {
            self.terminate(source, Terminator::Unreachable);
        }
        Ok(())
    }

    fn async_closure_callee(&self, ty: TypeId, owner: crate::names::types::ClosureId) -> bool {
        let types = &self.typed.types;
        matches!(types.get(types.callable_leaf(ty)), Shape::Closure(id, ..) if id == owner)
    }

    fn construct_async_closure_future(
        &mut self,
        source: NodeId,
        (ty, callee): (TypeId, ValueId),
        start: u32,
        captured: bool,
    ) -> BuildResult<()> {
        // Bound calls omit the receiver from the written arguments. Here
        // the closure is already known and the frame is built immediately,
        // so no later call specialization will supply its environment.
        let callee_ty = self.model.value(&self.body, callee).ty;
        let receiver = !captured && self.typed.types.captured_callable(callee_ty);
        let frame = self.model.async_closure_frame(
            self.typed,
            self.body.values.first(),
            receiver.then_some(callee),
            start as usize..self.model.arguments.len(),
        )?;
        self.eval(source, ty, frame);
        self.transfer_call_inputs(source, callee, start as usize + usize::from(captured));
        self.model.arguments.truncate(start as usize);
        Ok(())
    }

    fn construct_async_closure_method(
        &mut self,
        source: NodeId,
        (ty, storage): (TypeId, TypeId),
        start: u32,
        owner: crate::names::types::ClosureId,
    ) -> BuildResult<()> {
        let &[receiver, tuple] = &self.model.arguments[start as usize..] else {
            unreachable!()
        };
        self.model.arguments.truncate(start as usize);
        let Shape::Closure(_, _, _, environment) = self
            .typed
            .types
            .get(self.typed.async_closure_type(storage)?)
        else {
            unreachable!()
        };
        let captured = self.typed.environment(owner).is_some() || environment != UNIT;
        if captured {
            self.model.arguments.push(receiver);
        }
        let tuple_ty = self.model.value(&self.body, tuple).ty;
        if tuple_ty != UNIT {
            let Shape::Tuple(fields) = self.typed.types.get(tuple_ty) else {
                unreachable!()
            };
            let base = Place::Local(self.temporary_local(source, tuple));
            for (field, &ty) in self.typed.types.lists.get(fields).iter().enumerate() {
                let place = self.new_projection(
                    source,
                    base,
                    ty,
                    ProjectionKind::Field {
                        owner: tuple_ty,
                        selection: AggregateOp::TupleField(output_index(field)?),
                    },
                );
                let value = self.read(source, ty, place);
                self.model.arguments.push(value);
            }
        }
        self.construct_async_closure_future(source, (ty, receiver), start, captured)?;
        Ok(())
    }

    pub(super) fn transfer_call_inputs(&mut self, source: NodeId, callee: ValueId, first: usize) {
        if !self.scratch.pending_transfers.is_empty() {
            self.finish_transfer(source, callee, true);
            for index in first..self.model.arguments.len() {
                let value = self.model.arguments[index];
                self.finish_transfer(source, value, true);
            }
        }
    }

    pub(super) fn argument_temporaries(&mut self, callee: ValueId, start: u32) {
        let first = self.body.values.first();
        let callee = self.model.values[first + callee.index()].ty;
        if let Shape::Item(def, ..) = self.typed.types.get(callee)
            && self.typed.aggregates.constructors.contains_key(&def)
        {
            return;
        }
        for &argument in &self.model.arguments[start as usize..] {
            let mut value = argument;
            loop {
                let record = &self.model.values[first + value.index()];
                if self.typed.types.has_regions(record.ty) {
                    match record.kind {
                        Rvalue::Constrain(input) | Rvalue::Repeat(input) => {
                            value = input;
                            continue;
                        }
                        Rvalue::Aggregate(id) => {
                            let fields = &self.model.aggregates[id as usize].fields;
                            self.scratch.argument_fields.extend(
                                self.model.fields[fields.start as usize..fields.end as usize]
                                    .iter()
                                    .rev()
                                    .map(|&(_, field)| field),
                            );
                        }
                        Rvalue::Call { callee, args, .. }
                            if matches!(self.typed.types.get(self.model.values[first + callee.index()].ty),
                                Shape::Item(def, ..) if self.typed.aggregates.constructors.contains_key(&def)) =>
                        {
                            self.scratch
                                .argument_fields
                                .extend(self.model.call_operands(args).iter().rev().copied());
                        }
                        Rvalue::Borrow(place, _) => {
                            if let Some(Place::Temporary(temp)) =
                                self.model.place_root(&self.body, place)
                            {
                                if !self
                                    .model
                                    .promoted_temporaries
                                    .contains_key(&(first + temp.index()))
                                    && !self.scratch.extended_values.contains(&temp)
                                    && self.scratch.call_temporaries.last() != Some(&temp)
                                    && !self.model.temporary_ends.contains_key(&temp)
                                {
                                    self.scratch.call_temporaries.push(temp);
                                }
                            } else if let Place::Projection(id) = place {
                                let projection = self.model.projection(&self.body, id);
                                if let Place::Temporary(input) = projection.base
                                    && matches!(projection.kind, ProjectionKind::Dereference { .. })
                                {
                                    value = input;
                                    continue;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                let Some(next) = self.scratch.argument_fields.pop() else {
                    break;
                };
                value = next;
            }
        }
    }

    pub(super) fn reserve_arguments(
        &mut self,
        source: NodeId,
        children: Children,
        start: u32,
        call: ValueId,
    ) {
        let mut argument = start as usize;
        if let Syntax::MethodCall(receiver, ..) | Syntax::GenericMethodCall(receiver, ..) =
            self.syntax(source)
        {
            self.reserve_argument(receiver, argument, call);
            argument += 1;
        }
        for source in self.arena.children(children) {
            if self.active(source) {
                self.reserve_argument(source, argument, call);
                argument += 1;
            }
        }
    }

    fn reserve_argument(&mut self, source: NodeId, argument: usize, call: ValueId) {
        if self.place_expression(source).is_none() {
            return;
        }
        let mut value = self.model.arguments[argument];
        let first = self.body.values.first();
        while let Rvalue::Constrain(input) = self.model.values[first + value.index()].kind {
            value = input;
        }
        if self.scratch.implicit_mutable.contains(&value) {
            self.model.two_phase.insert(first + value.index(), call);
        }
    }
}
