//! SIMD pointer values use the ordinary interpreter's casts and address projection.
use super::{Constant, Failure, Frame, Machine, SimdSelection, ValueId};
use crate::{
    const_eval::{Requirement, values::integer},
    sema::{compiler_items::AddressOperation, model::Cast},
    types::instance::Instance,
};

impl Machine<'_, '_> {
    pub(super) fn const_address_lanes(
        &mut self,
        frame: &Frame,
        selected: &SimdSelection,
        inputs: &[ValueId],
        operation: AddressOperation,
        target: Instance,
    ) -> Result<Option<Constant>, Failure> {
        let lanes = selected.address_lanes(self.evaluator.facts(), operation)?;
        let [input, rest @ ..] = inputs else {
            return Err("SIMD address operation lost its operand".into());
        };
        let indices = if let (Some(element), &[indices]) = (lanes.element, rest) {
            if self.evaluator.facts().layouts.get(element).is_none() {
                self.waiting = Some(Requirement::FunctionBody(target));
                return Ok(None);
            }
            let (layout, work) = self
                .evaluator
                .address_layout(element, self.limits.steps.saturating_sub(self.work.steps))?;
            self.charge(work)?;
            Some((
                self.evaluator.field(Self::value(frame, indices)?, 0)?,
                element,
                layout.size,
            ))
        } else {
            None
        };
        let input = self.evaluator.field(Self::value(frame, *input)?, 0)?;
        let capacity = usize::try_from(lanes.count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(capacity)?;
        let mut result = Vec::with_capacity(capacity);
        for lane in 0..lanes.count {
            let pointer = self.evaluator.field(input, lane)?;
            let value = match operation {
                AddressOperation::Cast => {
                    self.evaluator
                        .cast(Cast::Pointer, lanes.source, lanes.result, pointer)?
                }
                AddressOperation::Recover => self.evaluator.cast(
                    Cast::IntegerToPointer,
                    lanes.source,
                    lanes.result,
                    pointer,
                )?,
                AddressOperation::Expose => {
                    return Err("SIMD provenance exposure is runtime-only".into());
                }
                AddressOperation::Offset => {
                    let (indices, element, size) =
                        indices.ok_or("constant SIMD offset lost its actual displacement lanes")?;
                    let displacement =
                        u64::try_from(integer(self.evaluator.field(indices, lane)?)?)
                            .map_err(|_| "SIMD displacement exceeds the machine word")?;
                    self.wrapping_address(pointer, displacement.wrapping_mul(size), element)?
                }
            };
            result.push(value);
        }
        let lanes = self.evaluator.fields(&result, None)?;
        self.evaluator.fields(&[lanes], None).map(Some)
    }
}
