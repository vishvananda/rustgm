//! Keep the selected conversion and suspension point in the authored async body.
use super::{Builder, Error, NodeId, NodeKey, Operation, Owner, Rvalue, ValueId};
use crate::sema::protocol_plans::{self, Kind};

impl Builder<'_> {
    pub(super) fn awaiting(&mut self, node: NodeId, operand: NodeId) -> Result<ValueId, Error> {
        if !matches!(self.body.owner, Owner::AsyncBody { .. }) {
            return Err(self.error(node, "await requires an authored async body"));
        }
        let Some(Operation::Await { plan }) = self.fact(node)?.operation else {
            return Err(self.error(node, "await lost its checked protocol plan"));
        };
        let checked = protocol_plans::checked(
            self.report,
            self.facts,
            self.source,
            NodeKey {
                node,
                ..self.source
            },
            plan,
        )?;
        let Kind::Await {
            operand: actual,
            into_future,
            poll,
            future,
            output,
            ..
        } = checked.kind
        else {
            return Err(self.error(node, "await has another checked protocol operation"));
        };
        if actual != operand || output != self.ty(node)? {
            return Err(self.error(node, "await changed its checked operand or output"));
        }
        let converted = self.implicit_call(node, into_future, self.value(operand)?)?;
        if self.body.values[converted.0 as usize].ty != future {
            return Err(self.error(node, "await conversion changed its checked future type"));
        }
        let method = self.protocol_callee(node, poll.callable)?;
        self.evaluate(
            node,
            output,
            Rvalue::Await {
                future: converted,
                poll: method,
                signature: poll.signature,
                plan,
            },
        )
    }
}
