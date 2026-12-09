//! Scalar extrema consume both operands of this reached call at their original precision.
use super::{Constant, Failure, Frame, Machine, code::Code, executed_calls::Answer};
use crate::{sema::model::Scalar, types::instance::Instance};

impl Machine<'_, '_> {
    pub(super) fn source_float_extremum(
        &mut self,
        body: &Code,
        frame: &Frame,
        position: u32,
        target: Instance,
    ) -> Result<Option<Answer>, Failure> {
        let Some((definition, operation)) =
            self.evaluator.checked_float_extremum(target, body.source)?
        else {
            return Ok(None);
        };
        self.charge(64)?;
        self.bodies.validate_entry(frame.body)?;
        if self
            .bodies
            .code(frame.body)
            .is_none_or(|current| !std::ptr::eq(current, body))
        {
            return Err("floating extremum belongs to another reached caller".into());
        }
        let arguments = super::reached_layout::checked_call_arguments(
            self.evaluator.facts(),
            body,
            frame,
            position,
            target,
            (definition, operation.ty()),
        )?;
        let Some(&[left, right]) = body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
        else {
            return Err("floating extremum requires two evaluated operand roots".into());
        };
        self.evaluator
            .facts()
            .source_bindings
            .as_deref()
            .ok_or("floating extremum lost its source catalog")?
            .check_const_call(definition)?;
        let operand = |id: crate::body::ir::ValueId| -> Result<_, Failure> {
            if body
                .values
                .get(id.0 as usize)
                .is_none_or(|value| value.ty != operation.ty())
            {
                return Err("floating extremum changed its actual operand type".into());
            }
            match Self::value(frame, id)?.as_scalar()? {
                Scalar::Float(bits) => Ok(bits),
                _ => Err("floating extremum lost the scalar floating representation".into()),
            }
        };
        let result = operation.evaluate(operand(left)?, operand(right)?)?;
        self.work.calls += 1;
        Ok(Some(Answer::Ready(Constant::scalar(Scalar::Float(result)))))
    }
}
