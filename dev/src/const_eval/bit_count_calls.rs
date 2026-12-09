//! A reached bit count consumes one exact evaluated integer and the actual source call.
use super::{Constant, Failure, Frame, Machine, code::Code, executed_calls::Answer};
use crate::{sema::model::Scalar, types::instance::Instance};
impl Machine<'_, '_> {
    pub(super) fn source_bit_count(
        &mut self,
        body: &Code,
        frame: &Frame,
        position: u32,
        target: Instance,
    ) -> Result<Option<Answer>, Failure> {
        let Some(selected) = self.evaluator.checked_bit_count(target, body.source)? else {
            return Ok(None);
        };
        self.charge(64)?;
        self.bodies.validate_entry(frame.body)?;
        if self
            .bodies
            .code(frame.body)
            .is_none_or(|current| !std::ptr::eq(current, body))
        {
            return Err("source bit count belongs to another reached caller".into());
        }
        let arguments = super::reached_layout::checked_call_arguments_with_signature(
            self.evaluator.facts(),
            body,
            frame,
            position,
            target,
            (selected.definition(), selected.output()),
            |actual, public| {
                public == selected.signature()
                    && selected.opened_matches(self.evaluator.facts(), actual)
            },
        )?;
        self.evaluator
            .facts()
            .source_bindings
            .as_deref()
            .ok_or("source bit count catalog disappeared")?
            .check_const_call(selected.definition())?;
        let Some([input, tail @ ..]) = body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
            .filter(|args| args.len() == selected.arity())
        else {
            return Err("source bit operation changed its evaluated arity".into());
        };
        if body
            .values
            .get(input.0 as usize)
            .is_none_or(|value| value.ty != selected.input())
        {
            return Err("source bit operation changed its actual integer type".into());
        }
        let bits = super::values::integer(Self::value(frame, *input)?)?;
        let result = if let [distance] = tail {
            if body.values.get(distance.0 as usize).is_none_or(|value| {
                value.ty != crate::types::TypeId::primitive(crate::types::Primitive::U32)
            }) {
                return Err("source rotation changed its actual shift type".into());
            }
            let distance = u32::try_from(super::values::integer(Self::value(frame, *distance)?)?)
                .map_err(|_| "source rotation shift exceeds u32")?;
            selected
                .rotate(bits, distance)
                .ok_or("source rotation lost its actual direction")?
        } else {
            selected
                .evaluate(bits)
                .ok_or(Failure::Fault("a nonzero bit count was executed on zero"))?
        };
        self.work.calls += 1;
        Ok(Some(Answer::Ready(Constant::scalar(Scalar::Integer(
            result,
        )))))
    }
}
