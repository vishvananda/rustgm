//! Preserve the cache hint's checked address and constant locality controls.
use super::{Kind, Lower, Primitive, Selected, Type, TypeId, ir};
use crate::{lex::token::Punctuation, lowir::asm, sema::target_features};

impl Lower<'_, '_, '_> {
    pub(super) fn prefetch(
        &mut self,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[pointer, access_ty, locality_ty, cache_ty], &[address, access, locality, cache]) =
            (parameters, inputs)
        else {
            return Err("LLVM prefetch requires a pointer and three checked controls");
        };
        if [access_ty, locality_ty, cache_ty] != [TypeId::primitive(Primitive::I32); 3]
            || result != TypeId::UNIT
            || self.context.types.kind(pointer)
                != Some(Kind::Pointer {
                    mutable: false,
                    pointee: TypeId::primitive(Primitive::I8),
                })
        {
            return Err("LLVM prefetch differs from its actual signature");
        }
        let [access, locality, cache] = [access, locality, cache].map(|input| {
            // Original stdarch computes these from its selected const argument.
            self.prefetch_control(input, &mut 32)
        });
        let (Some(access @ 0..=1), Some(locality @ 0..=3), Some(cache @ 0..=1)) =
            (access, locality, cache)
        else {
            return Err("LLVM prefetch requires its constant access, locality and cache controls");
        };
        // This x86 target profile has no instruction-cache prefetch capability.
        if cache == 0 {
            return Ok(Selected::Unit);
        }
        let address = self.value(address)?.runtime()?;
        let write = if let ir::Owner::Function { definition, .. } = self.body.owner {
            access == 1
                && target_features::enabled_in_body(self.context.ledger, definition, "prfchw")?
        } else {
            false
        };
        let bytes = match (write, locality) {
            (true, _) => ".byte 0x0f, 0x0d, 0x08",
            (false, 0) => ".byte 0x0f, 0x18, 0x00",
            (false, 1) => ".byte 0x0f, 0x18, 0x18",
            (false, 2) => ".byte 0x0f, 0x18, 0x10",
            (false, 3) => ".byte 0x0f, 0x18, 0x08",
            _ => return Err("invalid checked prefetch locality"),
        };
        let mut draft = self.context.output.assembly()?;
        draft.binding(asm::Kind::Pointer, Some(asm::Gpr::Ax), true, false, false)?;
        // CPPGM 0.13.4 lacks the prefetch mnemonics. The memory operand is [RAX].
        draft.text(bytes)?;
        let hint = draft.finish_memory(asm::SIDE_EFFECT, 0, 0, false, asm::Memory::ReadOnly)?;
        self.builder.asm(hint, &[address])?;
        Ok(Selected::Unit)
    }

    fn prefetch_control(&self, input: ir::ValueId, work: &mut u8) -> Option<i32> {
        *work = work.checked_sub(1)?;
        let value = self.value(input).ok()?.runtime().ok()?;
        if value.ty != Type::I32 {
            return None;
        }
        if let Some(bits) = self.builder.integer_bits(value) {
            let bits = u32::try_from(bits).ok()?;
            return Some(i32::from_ne_bytes(bits.to_ne_bytes()));
        }
        let ir::Rvalue::Binary {
            operator,
            left,
            right,
            ..
        } = self.body.values.get(input.0 as usize)?.kind
        else {
            return None;
        };
        let left = self.prefetch_control(left, work)?;
        let right = self.prefetch_control(right, work)?;
        match operator {
            Punctuation::And => Some(left & right),
            Punctuation::Or => Some(left | right),
            Punctuation::Caret => Some(left ^ right),
            Punctuation::ShiftLeft => left.checked_shl(u32::try_from(right).ok()?),
            Punctuation::ShiftRight => left.checked_shr(u32::try_from(right).ok()?),
            _ => None,
        }
    }
}
