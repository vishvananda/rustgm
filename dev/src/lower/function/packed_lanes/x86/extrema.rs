//! x86 extrema and reciprocal approximations preserve the instruction's lane semantics.
use super::{FloatingLanes, Lower, Selected, TypeId, ir};
use crate::lowir::vocabulary::Vector;

impl Lower<'_, '_, '_> {
    pub(super) fn floating_approximation_call(
        &mut self,
        lanes: FloatingLanes,
        square_root: bool,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[parameter], &[input]) = (parameters, inputs) else {
            return Err("LLVM x86 reciprocal approximation needs one checked input");
        };
        if parameter != result || !self.matches_floating_lanes(lanes, result)? {
            return Err(
                "LLVM x86 reciprocal approximation differs from its actual vector signature",
            );
        }
        let instruction = match (lanes.scalar, square_root) {
            (true, false) => Vector::Rcpss,
            (true, true) => Vector::Rsqrtss,
            (false, false) => Vector::Rcpps,
            (false, true) => Vector::Rsqrtps,
        };
        if !lanes.wide {
            let operand = self.vector_operand(input)?;
            // Scalar SSE leaves the upper three lanes from its destination.
            let right = lanes.scalar.then_some(operand);
            let value = self.builder.vector(instruction, operand, right, 0)?;
            return self.vector_result(value, result);
        }
        let source = self.vector_address(input)?;
        let destination = self
            .allocate(result)?
            .ok_or("wide reciprocal lost its destination")?;
        for offset in [0, 16] {
            let input = self.packed_part(source, offset)?;
            let value = self.builder.vector(instruction, input, None, 0)?;
            let part = destination.offset(&mut self.builder, offset)?;
            self.builder.store(value, part.operand)?;
        }
        Ok(Selected::Object(destination))
    }

    pub(super) fn floating_extremum_call(
        &mut self,
        lanes: FloatingLanes,
        maximum: bool,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[left_ty, right_ty], &[left, right]) = (parameters, inputs) else {
            return Err("LLVM x86 minimum or maximum needs its two checked inputs");
        };
        if left_ty != result || right_ty != result || !self.matches_floating_lanes(lanes, result)? {
            return Err("LLVM x86 minimum or maximum differs from its actual vector signature");
        }
        let instruction = match (maximum, lanes.doubles, lanes.scalar) {
            (false, false, false) => Vector::Minps,
            (false, false, true) => Vector::Minss,
            (false, true, false) => Vector::Minpd,
            (false, true, true) => Vector::Minsd,
            (true, false, false) => Vector::Maxps,
            (true, false, true) => Vector::Maxss,
            (true, true, false) => Vector::Maxpd,
            (true, true, true) => Vector::Maxsd,
        };
        self.packed_vector([left, right], result, instruction, lanes.wide)
    }
}
