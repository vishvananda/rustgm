//! A masked-off lane never dereferences its pointer. Stores follow lane order.
use super::{Address, LaneMemory, Lower, Selected, Type, ir};
use crate::lowir::{
    program::{Terminator, Value},
    vocabulary::Predicate,
};

#[derive(Clone, Copy)]
enum Pointers {
    Contiguous(Value),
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
        let stride = |ty: Type| u64::from(ty.bits() / 8);
        let values_ty = self.input_type(values)?;
        for (input, width) in [(values, ty), (masks, mask)] {
            let input = self.input_type(input)?;
            self.require_lane_storage(input, memory.count * stride(width))?;
        }
        let input = self.vector_address(values)?;
        let pointers = if memory.alignment.is_some() {
            Pointers::Contiguous(self.value(pointers)?.runtime()?)
        } else {
            let pointers_type = self.input_type(pointers)?;
            self.require_lane_storage(pointers_type, memory.count * stride(pointer))?;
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
        for lane in 0..memory.count {
            let at = self.offset(masks, lane * stride(mask))?;
            let flag = self.builder.load(mask, at.operand)?;
            let selected = self.builder.compare(Predicate::Ne, flag, zero)?;
            let active = self.builder.block()?;
            let next = self.builder.block()?;
            self.builder.terminate(Terminator::Branch {
                condition: selected.operand,
                yes: active,
                no: next,
            })?;
            self.builder.enter(active)?;
            let address = match pointers {
                Pointers::Contiguous(base) => {
                    let displacement = self
                        .builder
                        .integer(Type::I64, u128::from(lane * stride(ty)))?;
                    self.builder.index(Type::U8, base, displacement)?
                }
                Pointers::Vector(pointers) => {
                    let at = self.offset(pointers, lane * stride(pointer))?;
                    self.builder.load(pointer, at.operand)?
                }
            };
            self.transfer_masked_lane(ty, lane * stride(ty), input, gathered, address.operand)?;
            self.builder.terminate(Terminator::Jump(next))?;
            self.builder.enter(next)?;
        }
        Ok(gathered.map_or(Selected::Unit, Selected::Object))
    }

    fn transfer_masked_lane(
        &mut self,
        ty: Type,
        offset: u64,
        input: Address,
        gathered: Option<Address>,
        address: crate::lowir::program::Operand,
    ) -> Result<(), &'static str> {
        if let Some(output) = gathered {
            let to = self.offset(output, offset)?;
            let value = self.builder.load(ty, address)?;
            self.builder.store(value, to.operand)
        } else {
            let from = self.offset(input, offset)?;
            let value = self.builder.load(ty, from.operand)?;
            self.builder.store(value, address)
        }
    }
}
