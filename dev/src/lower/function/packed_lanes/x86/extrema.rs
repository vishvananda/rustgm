//! x86 minima and maxima select the second operand on unordered or equal input.
use super::{FloatingLanes, Lower, Selected, TypeId, ir};
use crate::lowir::vocabulary::Vector;

impl Lower<'_, '_, '_> {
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
