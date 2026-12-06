//! A masked-off lane never dereferences its pointer. Stores follow lane order.
use super::{Address, LaneMemory, Lower, Selected, Type, ir};
use crate::lowir::{program::Terminator, vocabulary::Predicate};

#[derive(Clone, Copy)]
enum Pointers {
    Contiguous(Address),
    Vector(Address),
}

impl Lower<'_, '_, '_> {
    pub(super) fn masked_lane_memory(
        &mut self,
        memory: LaneMemory,
        [values, pointers, masks]: [ir::ValueId; 3],
        store: bool,
    ) -> Result<Selected, &'static str> {
        let ty = self.context.representation(memory.value)?.result();
        let mask = self.context.representation(memory.mask)?.result();
        let pointer = self.context.representation(memory.pointer)?.result();
        if ty == Type::Void || mask == Type::Void || pointer != Type::Ptr {
            return Err("masked SIMD memory lost its native value, pointer or mask lane");
        }
        let extent = |ty: Type| {
            memory
                .count
                .checked_mul(u64::from(ty.bits() / 8))
                .ok_or("masked SIMD lane extent overflows")
        };
        let values_ty = self.input_type(values)?;
        for (input, width) in [(values, ty), (masks, mask)] {
            let input = self.input_type(input)?;
            self.require_lane_storage(input, extent(width)?)?;
        }
        let input = self.vector_address(values)?;
        let pointers = if memory.alignment.is_some() {
            Pointers::Contiguous(Address {
                operand: self.value(pointers)?.runtime()?.operand,
                align: 1,
            })
        } else {
            let pointers_type = self.input_type(pointers)?;
            self.require_lane_storage(pointers_type, extent(pointer)?)?;
            Pointers::Vector(self.vector_address(pointers)?)
        };
        let masks = self.vector_address(masks)?;
        let gathered = if store {
            None
        } else {
            let output = self
                .allocate(values_ty)?
                .ok_or("SIMD gather lost its result storage")?;
            self.write(Some(output), Selected::Object(input), values_ty)?;
            Some(output)
        };
        let zero = self.builder.integer(mask, 0)?;
        self.for_each_lane(memory.count, |lower, lane| {
            let at = lane.address(lower, masks, mask)?;
            let flag = lower.builder.load(mask, at)?;
            let selected = lower.builder.compare(Predicate::Ne, flag, zero)?;
            let active = lower.builder.block()?;
            let next = lower.builder.block()?;
            lower.builder.terminate(Terminator::Branch {
                condition: selected.operand,
                yes: active,
                no: next,
            })?;
            lower.builder.enter(active)?;
            let address = match pointers {
                Pointers::Contiguous(base) => lane.address(lower, base, ty)?,
                Pointers::Vector(pointers) => {
                    let at = lane.address(lower, pointers, pointer)?;
                    lower.builder.load(pointer, at)?.operand
                }
            };
            if let Some(output) = gathered {
                let to = lane.address(lower, output, ty)?;
                let value = lower.builder.load(ty, address)?;
                lower.builder.store(value, to)?;
            } else {
                let from = lane.address(lower, input, ty)?;
                let value = lower.builder.load(ty, from)?;
                lower.builder.store(value, address)?;
            }
            lower.builder.terminate(Terminator::Jump(next))?;
            lower.builder.enter(next)
        })?;
        Ok(gathered.map_or(Selected::Unit, Selected::Object))
    }
}
