//! Packed SSE4.2 string comparisons bind their implicit lengths and result registers.
use super::{Lower, Primitive, Selected, SimdShape, Type, TypeId, Value, ir};
use crate::{
    lowir::{asm, vocabulary::Convert},
    support::llvm_symbols::{PackedStrings, StringResult},
};

struct Inputs {
    vectors: [ir::ValueId; 2],
    lengths: Option<[ir::ValueId; 2]>,
    immediate: u8,
}

impl Lower<'_, '_, '_> {
    pub(super) fn packed_strings(
        &mut self,
        compare: PackedStrings,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let Inputs {
            vectors: [left, right],
            lengths,
            immediate,
        } = self.pcmp_inputs(compare, parameters, inputs, result)?;
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let condition = match compare.result {
            StringResult::Mask | StringResult::Index => result,
            _ => TypeId::primitive(Primitive::U8),
        };
        let output = self
            .allocate(condition)?
            .ok_or("LLVM packed string comparison lost its result storage")?;
        let operands = [
            self.pointer(left)?,
            self.pointer(right)?,
            self.pointer(output)?,
        ];
        let lengths = if let Some([left, right]) = lengths {
            Some([self.value(left)?.runtime()?, self.value(right)?.runtime()?])
        } else {
            None
        };
        let draft = self.context.output.assembly()?;
        let (assembly, arguments) =
            compare_instruction(draft, compare, immediate, operands, lengths)?;
        self.builder.asm(assembly, &arguments)?;
        match compare.result {
            StringResult::Mask => Ok(Selected::Object(output)),
            StringResult::Index => self
                .builder
                .load(Type::I32, output.operand)
                .map(Selected::Runtime),
            _ => {
                let flag = self.builder.load(Type::U8, output.operand)?;
                self.builder
                    .convert(Convert::Zext, Type::I32, flag)
                    .map(Selected::Runtime)
            }
        }
    }

    fn pcmp_inputs(
        &self,
        compare: PackedStrings,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Inputs, &'static str> {
        let integer = TypeId::primitive(Primitive::I32);
        let (left_ty, right_ty, immediate_ty, left, right, imm, lengths) =
            match (parameters, inputs) {
                (&[a_ty, la_ty, b_ty, lb_ty, imm_ty], &[a, la, b, lb, imm])
                    if compare.explicit_lengths && la_ty == integer && lb_ty == integer =>
                {
                    (a_ty, b_ty, imm_ty, a, b, imm, Some([la, lb]))
                }
                (&[a_ty, b_ty, imm_ty], &[a, b, imm]) if !compare.explicit_lengths => {
                    (a_ty, b_ty, imm_ty, a, b, imm, None)
                }
                _ => return Err("LLVM packed string comparison requires its actual operand list"),
            };
        let byte = TypeId::primitive(Primitive::I8);
        let shape = |ty| self.context.aggregates.simd_shape(self.context.types, ty);
        let output_matches = if compare.result == StringResult::Mask {
            let lane = if compare.explicit_lengths {
                TypeId::primitive(Primitive::U8)
            } else {
                byte
            };
            shape(result)? == (SimdShape::Ready { lane, count: 16 })
        } else {
            result == integer
        };
        if immediate_ty != byte
            || left_ty != right_ty
            || shape(left_ty)?
                != (SimdShape::Ready {
                    lane: byte,
                    count: 16,
                })
            || !output_matches
        {
            return Err("LLVM packed string comparison differs from its actual signature");
        }
        let immediate = self
            .x86_immediate_byte(imm)?
            .ok_or("LLVM packed string comparison requires a constant immediate")?;
        Ok(Inputs {
            vectors: [left, right],
            lengths,
            immediate,
        })
    }
}

fn compare_instruction(
    mut draft: asm::Draft<'_>,
    compare: PackedStrings,
    immediate: u8,
    [left, right, output]: [Value; 3],
    lengths: Option<[Value; 2]>,
) -> Result<(asm::AssemblyId, Vec<Value>), &'static str> {
    let mask = compare.result == StringResult::Mask;
    let mut arguments = Vec::with_capacity(5);
    arguments.push(left);
    draft.bind(
        asm::Kind::Vector,
        asm::Registers::Fixed(asm::FixedRegister::Vector(0)),
        true,
        if mask {
            asm::Output::Snapshot
        } else {
            asm::Output::None
        },
        mask,
    )?;
    arguments.extend(mask.then_some(output));
    draft.bind(
        asm::Kind::Vector,
        asm::Registers::Fixed(asm::FixedRegister::Vector(1)),
        true,
        asm::Output::None,
        false,
    )?;
    arguments.push(right);
    if let Some(lengths) = lengths {
        for register in [asm::Gpr::Ax, asm::Gpr::Dx] {
            draft.binding(
                asm::Kind::Integer(Type::I32),
                Some(register),
                true,
                false,
                false,
            )?;
        }
        arguments.extend(lengths);
    }
    if !mask {
        bind_status(&mut draft, compare.result)?;
        arguments.push(output);
    }
    let opcode = match (compare.explicit_lengths, mask) {
        (true, true) => 0x60,
        (true, false) => 0x61,
        (false, true) => 0x62,
        (false, false) => 0x63,
    };
    // CPPGM 0.13.4 has no PCMPxSTRx mnemonic. ModRM C1 selects XMM0 and XMM1.
    draft.text(&format!(
        ".byte 0x66, 0x0f, 0x3a, 0x{opcode:02x}, 0xc1, 0x{immediate:02x}"
    ))?;
    if let Some(condition) = flag_read(compare.result) {
        draft.text(condition)?;
    }
    let assembly = draft.finish_memory(asm::DUPLICABLE, 0, asm::FLAGS, false, asm::Memory::None)?;
    Ok((assembly, arguments))
}

fn bind_status(draft: &mut asm::Draft<'_>, result: StringResult) -> Result<(), &'static str> {
    if result == StringResult::Index {
        return draft.binding(
            asm::Kind::Integer(Type::I32),
            Some(asm::Gpr::Cx),
            false,
            true,
            true,
        );
    }
    // The index variant still overwrites ECX when the caller reads only a flag.
    draft.bind(
        asm::Kind::Integer(Type::I32),
        asm::Registers::Fixed(asm::FixedRegister::General(asm::Gpr::Cx)),
        false,
        asm::Output::Discard,
        true,
    )?;
    draft.binding(
        asm::Kind::Integer(Type::U8),
        Some(asm::Gpr::R8),
        false,
        true,
        true,
    )
}

const fn flag_read(result: StringResult) -> Option<&'static str> {
    Some(match result {
        StringResult::Above => "\nseta r8b",
        StringResult::Carry => "\nsetb r8b",
        StringResult::Overflow => "\nseto r8b",
        StringResult::Sign => "\nsets r8b",
        StringResult::Zero => "\nsete r8b",
        StringResult::Mask | StringResult::Index => return None,
    })
}
