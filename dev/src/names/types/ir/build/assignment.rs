use super::{BorrowKind, Builder, NodeId, Operation, Rvalue, Shape, Task, UNIT, ValueId};
use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};

impl Builder<'_> {
    pub(super) fn compound_place(&mut self, source: NodeId, left: NodeId) -> BuildResult<()> {
        // Inference has proved both operands primitive in the source body.
        // Evaluate the RHS first even when the operation uses a helper call.
        self.push(Task::CompoundCall(
            source,
            self.value.ok_or(Missing("lowered expression value"))?,
        ));
        self.push(Task::EvalPlace(left));
        Ok(())
    }

    pub(super) fn compound_call(&mut self, source: NodeId, right: ValueId) -> BuildResult<()> {
        let Operation::CompoundCall(item, borrow) = self.operation(source) else {
            unreachable!()
        };
        let Shape::Item(method, signature, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let place = self.place.take().ok_or(Missing("pending place"))?;
        let receiver = self.eval(
            source,
            borrow,
            Rvalue::Borrow(place, BorrowKind::MutableReceiver),
        );
        let callee = self.eval(source, item, Rvalue::Function(method));
        let args = output_index(self.model.arguments.len())?;
        self.model.arguments.extend([receiver, right]);
        let args =
            crate::names::types::ir::CallOperands::new(&mut self.model.large_calls, args, 2)?;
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
        Ok(())
    }
}
