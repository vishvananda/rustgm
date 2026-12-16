use super::{
    AdjustmentPath, BodyKind, BorrowKind, Builder, CallArgs, Children, DefId, Graph, Instruction,
    LocalRole, Model, NEVER, NodeId, Operation, Place, ProjectionKind, Rvalue, Scratch, Shape,
    Site, Syntax, Task, Terminator, TypeId, TypedCrate, UnaryOp, ValueId,
};
use crate::names::types::DerefStep;
use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};

impl Builder<'_> {
    pub(super) fn raw_address(&mut self, source: NodeId, operand: NodeId) {
        let Operation::RawAddress { mutable, readdress } = self.operation(source) else {
            unreachable!()
        };
        if readdress {
            let Syntax::Unary(UnaryOp::Deref, pointer) = self.syntax(self.pattern(operand)) else {
                unreachable!()
            };
            self.push(Task::Readdress(source));
            self.push(Task::Eval(pointer));
        } else {
            let kind = if mutable {
                BorrowKind::RawMutable
            } else {
                BorrowKind::RawShared
            };
            self.push(Task::Borrow(source, kind));
            self.push(Task::EvalPlace(operand));
        }
    }

    pub(super) fn call_generated_item(
        &mut self,
        source: NodeId,
        item: TypeId,
        inputs: &[ValueId],
    ) -> BuildResult<ValueId> {
        let Shape::Item(method, signature, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function { result, .. } = self.typed.types.get(signature) else {
            unreachable!()
        };
        let callee = self.eval(source, item, Rvalue::Function(method));
        let args = output_index(self.model.arguments.len())?;
        self.model.arguments.extend_from_slice(inputs);
        let args = crate::names::types::ir::CallOperands::new(
            &mut self.model.large_calls,
            args,
            output_index(inputs.len())?,
        )?;
        Ok(self.eval(
            source,
            result,
            Rvalue::Call {
                signature,
                callee,
                args,
                symbolic_result: false,
                forward_call_arguments: false,
                index_result: false,
            },
        ))
    }

    pub(super) fn begin_operator_call(
        &mut self,
        source: NodeId,
        left: NodeId,
        right: Option<NodeId>,
        mutable_receiver: bool,
    ) -> bool {
        let Some(Operation::OperatorCall(item, signature)) =
            self.scratch.facts.operation_at(self.typed, source)
        else {
            return false;
        };
        let item = self.specialize(item);
        let signature = self.specialize(signature);
        let Shape::Item(method, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let callee = self.eval(source, item, Rvalue::Function(method));
        self.push(Task::CallArgs(CallArgs {
            source,
            children: Children::default(),
            operator_rhs: right,
            index_result: false,
            borrowed_rhs: false,
            next: 0,
            callee: Some(callee),
            base: self.scratch.arguments.len(),
            signature,
            adapted_receiver: false,
        }));
        if mutable_receiver {
            let Shape::Function { parameters, .. } = self.typed.types.get(signature) else {
                unreachable!()
            };
            let borrow = self.typed.types.lists.get(parameters)[0];
            self.push(Task::OperatorReceiver(source, borrow));
            self.push(Task::EvalPlace(left));
        } else {
            self.push(Task::Eval(left));
        }
        true
    }

    pub(super) fn operator_receiver(&mut self, source: NodeId, borrow: TypeId) {
        let Some(place) = self.place.take() else {
            return;
        };
        let value = self.eval(
            source,
            borrow,
            Rvalue::Borrow(place, BorrowKind::MutableReceiver),
        );
        if self.typed.loan_profile {
            self.scratch.implicit_mutable.insert(value);
        }
    }
}

impl TypedCrate {
    pub(super) fn build_operator(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        (operator, method, site): (crate::names::external::Operator, DefId, Site),
        signature: TypeId,
    ) -> BuildResult<()> {
        use crate::names::external::Operator;
        let Shape::Function {
            parameters, result, ..
        } = self.types.get(signature)
        else {
            unreachable!()
        };
        let parameters = self.types.lists.get(parameters);
        let source = site.node;
        let mut builder = Builder::new(
            graph,
            self,
            model,
            scratch,
            method,
            site,
            result,
            BodyKind::Function(signature),
            None,
        )?;
        let (left, left_place) = builder.operator_input(source, parameters[0], 0);
        let value = match operator {
            Operator::Unary(op) => builder.eval(source, result, Rvalue::Unary(op, left, false)),
            Operator::Index(_) => {
                unreachable!("index trait methods require a source implementation")
            }
            Operator::Binary(op) => {
                let (right, _) = builder.operator_input(source, parameters[1], 1);
                if operator.assignment() {
                    let scalar = builder.model.value(&builder.body, left).ty;
                    let value = builder.eval(
                        source,
                        scalar,
                        Rvalue::Binary(op.compound_operator(), left, right),
                    );
                    builder.emit(source, Instruction::Store(left_place, value));
                    builder.unit(source);
                    builder.value.ok_or(Missing("lowered expression value"))?
                } else {
                    builder.eval(source, result, Rvalue::Binary(op, left, right))
                }
            }
        };
        builder.return_value(source, value);
        builder.commit()?;
        Ok(())
    }
}

impl Builder<'_> {
    fn operator_input(&mut self, source: NodeId, ty: TypeId, index: u32) -> (ValueId, Place) {
        let local = self.local(source, ty, None, LocalRole::Parameter(index));
        let mut place = Place::Local(local);
        let mut input = ty;
        if let Shape::Reference(_, _, referent) = self.typed.types.get(ty) {
            place = self.project(source, place, ty);
            input = referent;
        }
        (self.read(source, input, place), place)
    }
}

impl Builder<'_> {
    pub(super) fn begin_index_call(
        &mut self,
        source: NodeId,
        base: NodeId,
        index: NodeId,
        read: bool,
        (item, signature): (TypeId, TypeId),
        steps: std::ops::Range<u32>,
    ) {
        let item = self.specialize(item);
        let signature = self.specialize(signature);
        let Shape::Function {
            parameters, result, ..
        } = self.typed.types.get(signature)
        else {
            unreachable!()
        };
        let borrow = self.typed.types.lists.get(parameters)[0];
        let Shape::Item(method, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let callee = self.eval(source, item, Rvalue::Function(method));
        self.push(Task::IndexCallResult(source, result, read));
        self.push(Task::CallArgs(CallArgs {
            source,
            children: Children::default(),
            operator_rhs: Some(index),
            index_result: true,
            borrowed_rhs: false,
            next: 0,
            callee: Some(callee),
            base: self.scratch.arguments.len(),
            signature,
            adapted_receiver: false,
        }));
        self.push(Task::IndexCallReceiver(source, base, borrow, steps));
        if self
            .captured_adjustment(source, AdjustmentPath::Receiver)
            .is_none()
        {
            self.push(Task::EvalPlace(base));
        }
    }

    pub(super) fn index_call_receiver(
        &mut self,
        source: NodeId,
        base: NodeId,
        borrow: TypeId,
        steps: std::ops::Range<u32>,
    ) -> BuildResult<()> {
        let count = self
            .typed
            .autoderefs
            .get(&self.body.source.child(source))
            .copied()
            .unwrap_or(0);
        let ty = self.ty(base);
        let (place, _) = if steps.is_empty() {
            self.receiver_place(source, ty, count)?
        } else {
            self.overloaded_deref_place(source, ty, steps.start, steps.end - steps.start)?
        };
        self.place = None;
        // Indexing borrows the receiver immediately. Only method-call
        // reservations enter the two-phase loan table.
        let mutable = matches!(self.typed.types.get(borrow), Shape::Reference(true, ..));
        self.eval(
            source,
            borrow,
            Rvalue::Borrow(place, BorrowKind::receiver(mutable)),
        );
        Ok(())
    }

    pub(super) fn field_projection(
        &mut self,
        source: NodeId,
        owner: TypeId,
        read: bool,
    ) -> BuildResult<()> {
        let (selection, (base, owner)) = match self.operation(source) {
            Operation::Aggregate(selection) => (selection, self.autoderef_place(source, owner)?),
            Operation::FieldDeref(selection, first, count) => (
                selection,
                self.overloaded_deref_place(source, owner, first, count)?,
            ),
            Operation::DerefCall(step) => {
                let (base, ty) = self.overloaded_deref_place(source, owner, step, 1)?;
                if read {
                    self.read(source, ty, base);
                    if ty == NEVER {
                        self.terminate(source, Terminator::Unreachable);
                    }
                } else {
                    self.place = Some(base);
                }
                return Ok(());
            }
            _ => unreachable!(),
        };
        self.use_projected(
            source,
            base,
            ProjectionKind::Field { owner, selection },
            read,
        );
        Ok(())
    }

    fn overloaded_deref_place(
        &mut self,
        source: NodeId,
        owner: TypeId,
        first: u32,
        count: u32,
    ) -> BuildResult<(Place, TypeId)> {
        let owner = self.overloaded_deref_chain(source, owner, first..first + count)?;
        self.autoderef_place(source, owner)
    }

    pub(super) fn overloaded_deref_chain(
        &mut self,
        source: NodeId,
        mut owner: TypeId,
        steps: std::ops::Range<u32>,
    ) -> BuildResult<TypeId> {
        let first = steps.start;
        for index in steps {
            let step = self.typed.deref_steps[index as usize];
            let place = if index == first {
                self.receiver_place(source, owner, step.references())?.0
            } else {
                self.dereference_place(source, owner, step.references())?.0
            };
            let (place, target) = match step {
                DerefStep::Trait {
                    item, signature, ..
                } => {
                    let (reference, result) =
                        self.emit_deref_call(source, place, item, signature)?;
                    let Shape::Reference(_, _, target) = self.typed.types.get(result) else {
                        unreachable!()
                    };
                    (
                        self.project(source, Place::Temporary(reference), result),
                        target,
                    )
                }
                DerefStep::OwnedBox { owner, .. } => {
                    let owner = self.specialize(owner);
                    let (_, target) = self
                        .typed
                        .aggregates
                        .box_storage(&self.typed.types, owner)
                        .ok_or(Missing("box storage"))?;
                    (
                        self.new_projection(
                            source,
                            place,
                            target,
                            ProjectionKind::OwnedDeref { owner },
                        ),
                        target,
                    )
                }
            };
            self.place = Some(place);
            self.value = None;
            owner = target;
        }
        Ok(owner)
    }

    pub(super) fn emit_deref_call(
        &mut self,
        source: NodeId,
        place: Place,
        item: TypeId,
        signature: TypeId,
    ) -> BuildResult<(ValueId, TypeId)> {
        let signature = self.specialize(signature);
        let Shape::Function {
            parameters, result, ..
        } = self.typed.types.get(signature)
        else {
            unreachable!();
        };
        let borrow = self.typed.types.lists.get(parameters)[0];
        let mutable = matches!(self.typed.types.get(borrow), Shape::Reference(true, ..));
        let receiver = self.eval(
            source,
            borrow,
            Rvalue::Borrow(place, BorrowKind::receiver(mutable)),
        );
        let reference =
            self.call_with_values(source, item, signature, result, &[receiver], false)?;
        Ok((reference, result))
    }

    pub(super) fn adjust_deref_call(
        &mut self,
        source: NodeId,
        from: TypeId,
        step: u32,
        place: Option<Place>,
        captured: Option<(Place, TypeId, u32)>,
    ) -> BuildResult<()> {
        let DerefStep::Trait {
            item,
            signature,
            references,
        } = self.typed.deref_steps[step as usize]
        else {
            unreachable!();
        };
        let (base, owner, references) = match captured {
            Some(captured) => captured,
            None => (self.operand_place(place)?, from, references),
        };
        self.place = Some(base);
        let (base, _) = self.dereference_place(source, owner, references)?;
        self.emit_deref_call(source, base, item, signature)?;
        self.place = None;
        Ok(())
    }

    pub(super) fn index_call_result(&mut self, source: NodeId, reference: TypeId, read: bool) {
        let Some(value) = self.value else { return };
        let place = self.project(source, Place::Temporary(value), reference);
        if read {
            self.read(source, self.ty(source), place);
        } else {
            self.place = Some(place);
            self.value = None;
        }
    }
}
