//! Constant floating operations apply at each lane's declared precision.
use super::{Constant, Failure, Frame, Machine, SimdSelection, ValueId};
use crate::sema::compiler_items::FloatLaneMath;

impl Machine<'_, '_> {
    pub(super) fn const_float_math(
        &mut self,
        frame: &Frame,
        selected: &SimdSelection,
        inputs: &[ValueId],
        operation: FloatLaneMath,
    ) -> Result<Constant, Failure> {
        let (_, _, count) = selected.arithmetic_lanes(self.evaluator.facts())?;
        let [first, rest @ ..] = inputs else {
            return Err("source SIMD float operation lost its first operand".into());
        };
        let capacity = usize::try_from(count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(capacity)?;
        let first = self.evaluator.field(Self::value(frame, *first)?, 0)?;
        let mut sources = [first; 3];
        for (source, input) in sources[1..].iter_mut().zip(rest) {
            *source = self.evaluator.field(Self::value(frame, *input)?, 0)?;
        }
        let mut result = Vec::with_capacity(capacity);
        for index in 0..count {
            let first = self.evaluator.field(first, index)?.as_scalar()?;
            let mut operands = [first; 3];
            for (operand, source) in operands[1..operation.arity()].iter_mut().zip(&sources[1..]) {
                *operand = self.evaluator.field(*source, index)?.as_scalar()?;
            }
            result.push(Constant::scalar(operation.evaluate(operands)?));
        }
        let lanes = self.evaluator.fields(&result, None)?;
        self.evaluator.fields(&[lanes], None)
    }
}
