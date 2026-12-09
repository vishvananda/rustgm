//! Real builtin offsets emit the authenticated ordinary intrinsic and operands.
use super::{Builder, Error, NodeId, Operation, Rvalue, ValueId};
use crate::{
    body::ir::{ScalarId, ValueList},
    sema::displacement_plans::Step,
    sema::model::Scalar,
    types::{Kind, Primitive, TypeId},
};
impl Builder<'_> {
    pub(super) fn offset_value(&mut self, node: NodeId) -> Result<ValueId, Error> {
        let Some(Operation::OffsetOf { plan }) = self.fact(node)?.operation else {
            return Err(self.error(node, "offset expression lost its checked member plan"));
        };
        let plan = crate::sema::displacement_plans::checked(
            self.report,
            self.facts,
            self.source,
            crate::resolve::unit::NodeKey {
                node,
                ..self.source
            },
            plan,
        )?;
        let mut steps = plan.steps.iter().copied();
        let first = steps
            .next()
            .ok_or_else(|| self.error(node, "offset lost its checked storage path"))?;
        let mut offset = self.offset_step(node, first)?;
        for step in steps {
            let next = self.offset_step(node, step)?;
            offset = self.evaluate(
                node,
                TypeId::primitive(Primitive::Usize),
                Rvalue::Binary {
                    operands: crate::body::ir::BinaryOperands::Neither,
                    operator: crate::lex::token::Punctuation::Plus,
                    left: offset,
                    right: next,
                },
            )?;
        }
        Ok(offset)
    }

    fn offset_step(&mut self, node: NodeId, step: Step) -> Result<ValueId, Error> {
        let coordinates = step
            .coordinates(self.facts)
            .ok_or_else(|| self.error(node, "offset field lost its storage coordinates"))?;
        let Some(Kind::FunctionItem { item, .. }) = self.facts.types.kind(step.call.callable)
        else {
            return Err(self.error(node, "offset lost its actual intrinsic item"));
        };
        let callee = self.evaluate(
            node,
            step.call.callable,
            Rvalue::Function(crate::resolve::model::DefId(item.0)),
        )?;
        let mut values = [callee; 2];
        for (slot, operand) in values.iter_mut().zip(coordinates) {
            let scalar = ScalarId(self.index(node, self.body.scalars.len())?);
            self.body.scalars.push(Scalar::Integer(u128::from(operand)));
            *slot = self.evaluate(
                node,
                TypeId::primitive(Primitive::U32),
                Rvalue::Scalar(scalar),
            )?;
        }
        let start = self.index(node, self.body.arguments.len())?;
        self.body.arguments.extend(values);
        let end = self.index(node, self.body.arguments.len())?;
        self.evaluate(
            node,
            self.ty(node)?,
            Rvalue::Call {
                signature: step.call.signature,
                callee,
                arguments: ValueList { start, end },
            },
        )
    }
}
