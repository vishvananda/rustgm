//! Execute authenticated SIMD calls over the actual constant array fields.
use super::{Constant, Failure, Frame, Machine, code::Code, executed_calls::Answer};
use crate::{
    lex::token::Punctuation,
    sema::values::Overflow,
    types::{TypeId, aggregate::SimdShape, instance::Instance},
};
impl Machine<'_, '_> {
    pub(super) fn source_simd_call(
        &mut self,
        body: &Code,
        frame: &Frame,
        position: u32,
        target: Instance,
    ) -> Result<Option<Answer>, Failure> {
        let Some(selected) = self.evaluator.checked_source_simd(target, body.source)? else {
            return Ok(None);
        };
        if !selected.operation.const_executable() {
            return Err("source intrinsic constant execution is not implemented".into());
        }
        self.charge(64)?;
        self.bodies.validate_entry(frame.body)?;
        if self
            .bodies
            .code(frame.body)
            .is_none_or(|current| !std::ptr::eq(current, body))
        {
            return Err("source SIMD call belongs to another reached caller".into());
        }
        let facts = self.evaluator.facts();
        let arguments = super::reached_layout::checked_call_arguments_with_signature(
            facts,
            body,
            frame,
            position,
            target,
            (selected.definition, selected.output),
            |actual, public| {
                selected.opened_signature_matches(&facts.types, actual)
                    && selected.opened_signature_matches(&facts.types, public)
            },
        )?;
        facts
            .source_bindings
            .as_deref()
            .ok_or("source SIMD catalog disappeared")?
            .check_const_call(selected.definition)?;
        let inputs = body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
            .ok_or("source SIMD call lost its operands")?;
        if inputs.len() != selected.inputs().len()
            || inputs.iter().zip(selected.inputs()).any(|(id, &ty)| {
                body.values
                    .get(id.0 as usize)
                    .is_none_or(|value| value.ty != ty)
            })
        {
            return Err("source SIMD call changed its actual argument types".into());
        }
        let lanes = match (selected.operation.arithmetic(), inputs, selected.inputs()) {
            (None, &[input], &[lane_type]) => {
                self.const_simd_splat(selected.output, lane_type, Self::value(frame, input)?)?
            }
            (Some(operator), &[left, right], _) => {
                let (lane, _, count) = selected.arithmetic_lanes(facts)?;
                self.const_simd_arithmetic(
                    operator,
                    lane,
                    count,
                    [Self::value(frame, left)?, Self::value(frame, right)?],
                )?
            }
            _ => return Err("source SIMD call has a different operand count".into()),
        };
        let vector = self.evaluator.fields(&[lanes], None)?;
        self.work.calls += 1;
        Ok(Some(Answer::Ready(vector)))
    }

    fn const_simd_splat(
        &mut self,
        output: TypeId,
        lane_type: TypeId,
        value: Constant,
    ) -> Result<Constant, Failure> {
        let facts = self.evaluator.facts();
        let SimdShape::Ready { lane, count } = facts.aggregates.simd_shape(&facts.types, output)?
        else {
            return Err("source simd_splat requires a closed SIMD vector type".into());
        };
        if lane != lane_type {
            return Err(
                "invalid monomorphization of simd_splat: the value's type is not the vector's element type"
                    .into(),
            );
        }
        self.charge(usize::try_from(count).map_err(|_| "simd_splat lane count overflow")?)?;
        self.evaluator.repeat(value, count)
    }

    fn const_simd_arithmetic(
        &mut self,
        operator: Punctuation,
        lane: TypeId,
        count: u64,
        [left, right]: [Constant; 2],
    ) -> Result<Constant, Failure> {
        let capacity = usize::try_from(count).map_err(|_| "SIMD arithmetic lane count overflow")?;
        self.charge(capacity)?;
        let left = self.evaluator.field(left, 0)?;
        let right = self.evaluator.field(right, 0)?;
        let mut lanes = Vec::with_capacity(capacity);
        for index in 0..count {
            lanes.push(self.evaluator.binary(
                operator,
                lane,
                self.evaluator.field(left, index)?,
                self.evaluator.field(right, index)?,
                Overflow::Wrapping,
            )?);
        }
        self.evaluator.fields(&lanes, None)
    }
}
