//! Masked SIMD memory uses the interpreter's ordinary aligned raw transfers.
use super::{Constant, Failure, Frame, Machine, SimdSelection, ValueId, mask_lane};
use crate::{
    const_eval::memory::RawAlignment,
    sema::{
        compiler_items::{LaneMemory, MemoryAlignment, MemoryOperation},
        values::{Reader, View},
    },
};

#[derive(Clone, Copy)]
enum Pointers {
    Contiguous { base: Constant, stride: u64 },
    Vector(Constant),
}

impl Machine<'_, '_> {
    pub(super) fn const_masked_memory(
        &mut self,
        frame: &Frame,
        selected: &SimdSelection,
        inputs: &[ValueId],
        operation: MemoryOperation,
    ) -> Result<Option<Constant>, Failure> {
        let memory = selected.masked_memory_lanes(self.evaluator.facts(), operation)?;
        let [first, pointer, third] = *inputs else {
            return Err("constant SIMD memory lost its actual arguments".into());
        };
        let [values, pointers, masks] = operation.operands([first, pointer, third]);
        let store = operation.stores();
        let count = usize::try_from(memory.count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(count)?;
        let (pointers, alignment) =
            self.simd_memory_pointers(Self::value(frame, pointers)?, memory)?;
        let values = self.evaluator.field(Self::value(frame, values)?, 0)?;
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
                let address = match pointers {
                    Pointers::Contiguous { base, stride } => {
                        self.wrapping_address(base, lane * stride, memory.value)?
                    }
                    Pointers::Vector(pointers) => self.evaluator.field(pointers, lane)?,
                };
                let written = store
                    .then(|| self.evaluator.field(values, lane))
                    .transpose()?;
                let Some(value) =
                    self.typed_pointer_transfer(memory.value, address, written, alignment)?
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

    fn simd_memory_pointers(
        &mut self,
        pointer: Constant,
        memory: LaneMemory,
    ) -> Result<(Pointers, RawAlignment), Failure> {
        let Some(alignment) = memory.alignment else {
            return Ok((
                Pointers::Vector(self.evaluator.field(pointer, 0)?),
                RawAlignment::Required,
            ));
        };
        let element = self.footprint(memory.value)?;
        let (align, access) = match alignment {
            MemoryAlignment::Unaligned => (1, RawAlignment::Unaligned),
            MemoryAlignment::Element => (element.align, RawAlignment::Required),
            MemoryAlignment::Vector => {
                (self.footprint(memory.vector)?.align, RawAlignment::Required)
            }
        };
        self.check_simd_base_alignment(pointer, align)?;
        Ok((
            Pointers::Contiguous {
                base: pointer,
                stride: element.size,
            },
            access,
        ))
    }

    fn check_simd_base_alignment(
        &mut self,
        pointer: Constant,
        alignment: u32,
    ) -> Result<(), Failure> {
        if alignment == 1 {
            return Ok(());
        }
        let aligned = match Reader::new(self.evaluator.facts()).view(pointer)? {
            View::Address { bits } => bits.is_multiple_of(u64::from(alignment)),
            View::Reference(_) => {
                let (address, work) = self
                    .evaluator
                    .word_address(pointer, self.limits.steps.saturating_sub(self.work.steps))?;
                self.charge(work)?;
                let referent = Reader::new(self.evaluator.facts())
                    .location(address.root())?
                    .ty;
                self.footprint(referent)?.align >= alignment
                    && address.offset().is_multiple_of(u64::from(alignment))
            }
            _ => false,
        };
        if aligned {
            Ok(())
        } else {
            Err(Failure::Fault(
                "constant masked SIMD memory base is unaligned",
            ))
        }
    }
}
