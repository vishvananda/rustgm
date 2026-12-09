//! Operator receivers use the same explicit place, borrow and evaluation-order machinery.
use super::{Builder, Error, List, NodeId, NodeKey, Operation, Rvalue, ValueId, ValueList};
use crate::{sema::invocations::Invocation, support::call_traits::CallTrait};
#[cfg(test)]
#[path = "../../../tests/invariants/indirect_reads.rs"]
mod tests;
impl Builder<'_> {
    pub(super) fn invocation(&self, node: NodeId) -> Option<Invocation> {
        self.facts
            .invocations
            .get(&NodeKey {
                node,
                ..self.source
            })
            .copied()
            .filter(|selected| !self.direct_defining_call(node, *selected))
    }
    fn direct_defining_call(&self, node: NodeId, selected: Invocation) -> bool {
        if selected.kind.is_some() || selected.dereferences != 0 || selected.borrow.is_some() {
            return false;
        }
        let Some(crate::types::Kind::FunctionItem { item, .. }) =
            self.facts.types.kind(selected.receiver)
        else {
            return false;
        };
        let crate::body::ir::Owner::Function { definition, .. } = self.body.owner else {
            return false;
        };
        if !matches!(
            self.facts.function_context(definition, self.source),
            Ok(
                crate::sema::function_context::FunctionContext::ConstFunction
                    | crate::sema::function_context::FunctionContext::Comptime
                    | crate::sema::function_context::FunctionContext::ConstTraitDefault { .. }
            )
        ) || self
            .facts
            .associated
            .trait_owner(crate::resolve::model::DefId(item.0))
            .is_none_or(|owner| self.facts.associated.constant_trait(owner) != Some(true))
        {
            return false;
        }
        let crate::syntax::ast::Kind::Call { callee, .. } = self.kind(node) else {
            return false;
        };
        self.facts
            .node(NodeKey {
                node: callee,
                ..self.source
            })
            .is_some_and(|fact| {
                fact.ty == Some(selected.receiver)
                    && fact.reference
                        == Some(crate::resolve::model::Target::Definition(
                            crate::resolve::model::DefId(item.0),
                        ))
            })
    }
    pub(super) fn invocation_receiver(
        &mut self,
        node: NodeId,
        callee: NodeId,
    ) -> Result<(), Error> {
        let place = self.pop_place(callee)?;
        let Some(mut place) = place.filter(|_| self.current.is_some()) else {
            return Ok(());
        };
        let selected = self
            .invocation(node)
            .ok_or_else(|| self.error(node, "missing call operator selection"))?;
        let key = NodeKey {
            node,
            ..self.source
        };
        let access = if let Some(id) = self.facts.methods.invocation_operand(key) {
            let plan = crate::sema::protocol_plans::checked(
                self.report,
                self.facts,
                self.source,
                key,
                id,
            )?;
            if !matches!(
                plan.kind,
                crate::sema::protocol_plans::Kind::Invocation { .. }
            ) {
                return Err(self.error(node, "call callee received another actual protocol"));
            }
            place = self.access_call_place(
                node,
                place,
                plan,
                crate::sema::closures::AccessKind::Invocation,
            )?;
            true
        } else {
            false
        };
        let dereferences = if access {
            selected.dereferences
        } else {
            self.remaining_receiver_dereferences(
                node,
                crate::sema::closures::AccessKind::Invocation,
                selected.dereferences,
            )?
        };
        let value = self.receiver_value(
            node,
            place,
            dereferences,
            selected.borrow,
            selected.receiver,
            crate::body::ir::BorrowKind::TwoPhase,
        )?;
        self.scratch.receivers.insert(node, value);
        Ok(())
    }
    pub(super) fn invoke_operator(
        &mut self,
        node: NodeId,
        kind: CallTrait,
        receiver: ValueId,
        arguments: List,
    ) -> Result<ValueId, Error> {
        if let Some(call) = self
            .invocation(node)
            .and_then(|selected| selected.async_call)
        {
            return self.invoke_async_member(node, call, receiver, arguments);
        }
        let Some(Operation::Call { signature, .. }) = self.fact(node)?.operation else {
            return Err(self.error(node, "missing call signature"));
        };
        let arguments = self.call_inputs(node, arguments, Some(receiver))?;
        self.evaluate(
            node,
            self.ty(node)?,
            Rvalue::Invoke {
                kind,
                signature,
                arguments,
            },
        )
    }

    fn invoke_async_member(
        &mut self,
        node: NodeId,
        call: crate::sema::iteration::Call,
        receiver: ValueId,
        arguments: List,
    ) -> Result<ValueId, Error> {
        let Some(crate::types::Kind::Function {
            parameters, result, ..
        }) = self.facts.types.kind(call.signature)
        else {
            return Err(self.error(node, "async call lost its actual opened member signature"));
        };
        let Some([required, tuple]) = self.facts.types.list(parameters) else {
            return Err(self.error(node, "async call requires its actual receiver and tuple"));
        };
        if self.body.values[receiver.0 as usize].ty != *required || self.ty(node)? != result {
            return Err(self.error(
                node,
                "async call changed its checked receiver or lending result",
            ));
        }
        let tuple = *tuple;
        let fields = self.call_inputs(node, arguments, None)?;
        let tuple = self.evaluate(
            node,
            tuple,
            Rvalue::Aggregate {
                variant: None,
                fields,
            },
        )?;
        let callee = self.protocol_callee(node, call.callable)?;
        let start = self.index(node, self.body.arguments.len())?;
        self.body.arguments.extend([receiver, tuple]);
        let end = self.index(node, self.body.arguments.len())?;
        self.evaluate(
            node,
            result,
            Rvalue::Call {
                signature: call.signature,
                callee,
                arguments: ValueList { start, end },
            },
        )
    }
    pub(super) fn call_inputs(
        &mut self,
        node: NodeId,
        arguments: List,
        receiver: Option<ValueId>,
    ) -> Result<ValueList, Error> {
        let start = self.index(node, self.body.arguments.len())?;
        self.body.arguments.extend(receiver);
        for &argument in self
            .report
            .package
            .unit(self.source.file)
            .configured
            .ast
            .list(arguments)
        {
            if self.active(argument) {
                self.body.arguments.push(self.value(argument)?);
            }
        }
        let end = self.index(node, self.body.arguments.len())?;
        Ok(ValueList { start, end })
    }
}
