use super::{BorrowKind, Builder, NodeId, Operation, Rvalue, Shape, Task, UNIT, ValueId};

impl Builder<'_> {
    pub(super) fn compound_place(&mut self, source: NodeId, left: NodeId) {
        // Inference has proved both operands primitive in the source body.
        // Evaluate the RHS first even when the operation uses a helper call.
        self.push(Task::CompoundCall(source, self.value.unwrap()));
        self.push(Task::EvalPlace(left));
    }

    pub(super) fn compound_call(&mut self, source: NodeId, right: ValueId) {
        let Operation::CompoundCall(item, borrow) = self.operation(source) else {
            unreachable!()
        };
        let Shape::Item(method, signature, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let place = self.place.take().unwrap();
        let receiver = self.eval(
            source,
            borrow,
            Rvalue::Borrow(place, BorrowKind::MutableReceiver),
        );
        let callee = self.eval(source, item, Rvalue::Function(method));
        let args = self.model.arguments.len() as u32;
        self.model.arguments.extend([receiver, right]);
        let args = crate::names::types::ir::CallOperands::new(&mut self.model.large_calls, args, 2);
        self.eval(
            source,
            UNIT,
            Rvalue::Call {
                signature,
                callee,
                args,
                symbolic_result: false,
                forward_call_arguments: true,
                index_result: false,
            },
        );
    }
}
