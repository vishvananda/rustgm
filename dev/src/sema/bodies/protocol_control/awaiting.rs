//! Type an await using ordinary calls of the actual source roles.
use super::super::Constructor;
use super::{Checker, Error, NodeId, OpenKind, OpenPlan, TermId};
use crate::{
    resolve::bindings::FeatureName,
    sema::{coroutine_methods, model::Function},
    syntax::{
        ast::{BlockFlavor, Kind, Unary},
        token_tree::Span,
    },
};

impl Checker<'_> {
    pub(in crate::sema::bodies) fn require_supported_suspension_syntax(
        &self,
        node: NodeId,
    ) -> Result<(), Error> {
        match self.kind(node) {
            Kind::Block {
                flavor: BlockFlavor::Gen | BlockFlavor::GenMove,
                ..
            } => self.require_generator_owner(node),
            Kind::Yield(_) => Err(self.error(node, "yield requires an actual generated body")),
            _ => Ok(()),
        }
    }

    fn require_generator_owner(&self, node: NodeId) -> Result<(), Error> {
        let key = self.key(node);
        let unit = self.report.package.unit(key.file);
        let start = unit.configured.ast.node(node).span.start;
        let keyword = Span {
            start,
            end: start + 3,
        };
        let feature = FeatureName::new("gen_blocks").map_err(|e| self.error(node, e))?;
        if !self
            .report
            .package
            .requested_gen_blocks()
            .map_err(|e| self.error(node, e))?
            && !self
                .report
                .macro_allowances()
                .allows_at(key.file, keyword, &feature)?
        {
            return Err(self.error(node, "generator blocks require gen_blocks"));
        }
        self.report
            .resolution
            .generator_block(self.state.module, node)
            .ok_or_else(|| self.error(node, "generator block has no authored body identity"))?;
        Err(self.error(
            node,
            "generator blocks require generated coroutine lowering",
        ))
    }

    pub(in crate::sema) fn publish_function_shape(
        &mut self,
        function: Function,
    ) -> Result<(), Error> {
        self.facts.typed_function_bodies.insert(function.definition);
        let plans = &self.state.call_types.protocol_plans;
        self.facts
            .prepare_authored_future_shape(self.report, &function, || {
                plans
                    .iter()
                    .any(|plan| matches!(plan.kind, OpenKind::Await { .. }))
            })
    }

    pub(in crate::sema::bodies) fn postfix_protocol(
        &mut self,
        node: NodeId,
        operand: NodeId,
        operator: Unary,
    ) -> Result<TermId, Error> {
        match operator {
            Unary::Try => self.question_mark(node, operand),
            Unary::Await => self.await_expression(node, operand),
            _ => Err(self.error(node, "postfix expression has a different protocol")),
        }
    }

    fn await_expression(&mut self, node: NodeId, operand: NodeId) -> Result<TermId, Error> {
        self.require_async_body(node)?;
        let protocol = coroutine_methods::await_protocol(self.facts)
            .map_err(|message| self.error(node, message))?;
        let into_future = self.protocol_call(node, protocol.into_future)?;
        let input = self.child(node, into_future.signature, 0)?;
        self.coerce(operand, input)?;
        let future = self.child(node, into_future.signature, 1)?;
        let poll = self.protocol_call(node, protocol.poll_method)?;
        let receiver = self.child(node, poll.signature, 0)?;
        if !matches!(self.head(node, receiver)?, Some(Constructor::Adt(item, _) | Constructor::AdtArgs(item, _)) if item == protocol.pin)
        {
            return Err(self.error(node, "await poll requires its actual Pin receiver"));
        }
        let reference = self.child(node, receiver, 0)?;
        let referent = self.child(node, reference, 0)?;
        self.shape_equation(node, future, referent)?;
        let result = self.child(node, poll.signature, 2)?;
        if !matches!(self.head(node, result)?, Some(Constructor::Adt(item, _) | Constructor::AdtArgs(item, _)) if item == protocol.poll)
        {
            return Err(self.error(node, "await poll must return its actual Poll type"));
        }
        let output = self.child(node, result, 0)?;
        self.retain_try(OpenPlan {
            node,
            kind: OpenKind::Await {
                operand,
                into_future,
                poll,
                future,
                output,
                variants: [protocol.ready, protocol.pending],
            },
        })?;
        Ok(output)
    }

    fn require_async_body(&self, node: NodeId) -> Result<(), Error> {
        if self.checking_async_block() {
            return Ok(());
        }
        let function = self
            .state
            .environment_owner
            .and_then(|id| self.facts.function_indices.get(&id))
            .and_then(|&index| self.facts.functions.get(index))
            .filter(|function| function.body == Some(self.state.body))
            .ok_or_else(|| self.error(node, "await is only allowed inside an async body"))?;
        if self
            .facts
            .async_body_output(self.report, function)?
            .is_none()
        {
            return Err(self.error(node, "await is only allowed inside an async body"));
        }
        Ok(())
    }
}
