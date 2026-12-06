//! Masked SIMD memory uses the interpreter's ordinary aligned raw transfers.
use super::{Constant, Failure, Frame, Machine, SimdSelection, ValueId, mask_lane};
use crate::const_eval::memory::RawAlignment;

impl Machine<'_, '_> {
    pub(super) fn const_masked_memory(
        &mut self,
        frame: &Frame,
        selected: &SimdSelection,
        inputs: &[ValueId],
        store: bool,
    ) -> Result<Option<Constant>, Failure> {
        let memory = selected.masked_memory_lanes(self.evaluator.facts(), store)?;
        let [values, pointers, masks] = *inputs else {
            return Err("constant SIMD memory lost its actual arguments".into());
        };
        let count = usize::try_from(memory.count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(count)?;
        let values = self.evaluator.field(Self::value(frame, values)?, 0)?;
        let pointers = self.evaluator.field(Self::value(frame, pointers)?, 0)?;
        let masks = self.evaluator.field(Self::value(frame, masks)?, 0)?;
        let true_bits = u128::MAX >> (128 - memory.mask_bits);
        let mut gathered = Vec::with_capacity(if store { 0 } else { count });
        for lane in 0..memory.count {
            let active = mask_lane(
                self.evaluator.field(masks, lane)?,
                true_bits,
                "masked SIMD memory lane must be zero or all ones",
            )?;
            if active {
                let address = self.evaluator.field(pointers, lane)?;
                let written = store
                    .then(|| self.evaluator.field(values, lane))
                    .transpose()?;
                let Some(value) = self.typed_pointer_transfer(
                    memory.value,
                    address,
                    written,
                    RawAlignment::Required,
                )?
                else {
                    return Ok(None);
                };
                if !store {
                    gathered.push(value);
                }
            } else if !store {
                gathered.push(self.evaluator.field(values, lane)?);
            }
        }
        if store {
            return self.evaluator.fields(&[], None).map(Some);
        }
        let lanes = self.evaluator.fields(&gathered, None)?;
        self.evaluator.fields(&[lanes], None).map(Some)
    }
}
