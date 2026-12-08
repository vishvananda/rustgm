//! Exception controls and the destructive input of VFIXUPIMM are independent.
use super::{Convert, Lower, Primitive, Selected, Type, TypeId, ir, vector_register};
use crate::{
    lowir::asm::{self, FixedRegister, Output, Registers},
    support::llvm_symbols::{FloatFixup, VectorWidth},
};

use super::rounded_conversions::{Rounding, shape};

impl Lower<'_, '_, '_> {
    pub(super) fn fp_fixup(
        &mut self,
        operation: FloatFixup,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (
            &[a, b, table, immediate, mask, ref control @ ..],
            &[left, right, rules, imm, bits, ref sae @ ..],
        ) = (parameters, inputs)
        else {
            return Err("LLVM floating fixup requires three vectors, an immediate and a mask");
        };
        let (register, width) = vector_register(operation.width);
        let (float, integer, lane_bits) = if operation.double {
            (Primitive::F64, Primitive::I64, 64)
        } else {
            (Primitive::F32, Primitive::I32, 32)
        };
        let count = width / lane_bits;
        let mask_ty = if count == 16 {
            Primitive::U16
        } else {
            Primitive::U8
        };
        let wide = operation.width == VectorWidth::Zmm || operation.scalar;
        let i32_ty = TypeId::primitive(Primitive::I32);
        let shape_of = |ty| self.context.aggregates.simd_shape(self.context.types, ty);
        if shape_of(a)? != shape(float, count)
            || shape_of(b)? != shape(float, count)
            || shape_of(result)? != shape(float, count)
            || shape_of(table)? != shape(integer, count)
            || immediate != i32_ty
            || mask != TypeId::primitive(mask_ty)
        {
            return Err("LLVM floating fixup differs from its actual signature");
        }
        let rounding = match (control, sae, wide) {
            ([], [], false) => Rounding::sae(operation.width, 4)?,
            (&[ty], &[value], true) if ty == i32_ty => {
                let mode = self
                    .x86_i32_control(value)
                    .ok_or("LLVM floating fixup requires constant SAE")?;
                let width = if operation.scalar && mode == 8 {
                    VectorWidth::Zmm
                } else {
                    operation.width
                };
                let mode = u128::try_from(mode)
                    .map_err(|_| "LLVM floating fixup requires a nonnegative SAE mode")?;
                Rounding::sae(width, mode)?
            }
            _ => return Err("LLVM floating fixup changed its SAE operands"),
        };
        let immediate = self
            .x86_i32_control(imm)
            .and_then(|n| u8::try_from(n).ok())
            .ok_or("LLVM floating fixup requires a constant byte immediate")?;
        let mask = self.value(bits)?.runtime()?;
        let mask = if mask_ty == Primitive::U8 {
            self.builder.convert(Convert::Zext, Type::U16, mask)?
        } else {
            mask
        };
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let rules = self.vector_address(rules)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM floating fixup has no result storage")?;
        let arguments = [
            mask,
            self.pointer(left)?,
            self.pointer(output)?,
            self.pointer(right)?,
            self.pointer(rules)?,
        ];
        let assembly = encode(
            self.context.output.assembly()?,
            operation,
            register,
            rounding,
            immediate,
        )?;
        self.builder.asm(assembly, &arguments)?;
        Ok(Selected::Object(output))
    }
}

fn encode(
    mut draft: asm::Draft<'_>,
    operation: FloatFixup,
    register: asm::Kind,
    rounding: Rounding,
    immediate: u8,
) -> Result<asm::AssemblyId, &'static str> {
    draft.bind(
        asm::Kind::Mask(Type::U16),
        Registers::Fixed(FixedRegister::Mask(1)),
        true,
        Output::None,
        false,
    )?;
    // A is the old destination as well as the merge value. B supplies vvvv
    // (and the untouched scalar upper lanes). The integer table is ModRM.r/m.
    for (id, output) in [(0, Output::Snapshot), (1, Output::None), (2, Output::None)] {
        draft.bind(
            register,
            Registers::Fixed(FixedRegister::Vector(id)),
            true,
            output,
            false,
        )?;
    }
    let mode = 0x75 | if operation.double { 0x80 } else { 0 };
    let control = rounding.prefix(1) | if operation.zero { 0x80 } else { 0 };
    let opcode = if operation.scalar { 0x55 } else { 0x54 };
    draft.text(&format!(
        ".byte 0x62, 0xf3, {mode:#04x}, {control:#04x}, {opcode:#04x}, 0xc2, {immediate:#04x}"
    ))?;
    rounding.finish(draft, true)
}
