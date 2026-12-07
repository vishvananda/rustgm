//! Scalar SSE comparisons convert the machine flags to the declared integer predicate.
use super::{FloatingLanes, Lower, Primitive, Selected, Type, TypeId, ir};
use crate::{
    lowir::{asm, vocabulary::Convert},
    support::llvm_symbols::{ScalarCompare, ScalarPredicate},
};

impl Lower<'_, '_, '_> {
    pub(super) fn scalar_status_compare(
        &mut self,
        compare: ScalarCompare,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[left_ty, right_ty], &[left, right]) = (parameters, inputs) else {
            return Err("LLVM COMI requires two checked vector inputs");
        };
        let lanes = FloatingLanes {
            doubles: compare.doubles,
            scalar: true,
            wide: false,
        };
        if result != TypeId::primitive(Primitive::I32)
            || left_ty != right_ty
            || !self.matches_floating_lanes(lanes, left_ty)?
        {
            return Err("LLVM COMI differs from its actual signature");
        }
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let output = self
            .allocate(TypeId::primitive(Primitive::U8))?
            .ok_or("LLVM COMI lost its condition byte")?;
        let left = self.pointer(left)?;
        let right = self.pointer(right)?;
        let output_pointer = self.pointer(output)?;
        // The reversed ordered comparisons can use the carry-clear conditions.
        let (left, right) = match compare.predicate {
            ScalarPredicate::Less | ScalarPredicate::LessEqual => (right, left),
            _ => (left, right),
        };
        let assembly = emit(self.context.output.assembly()?, compare)?;
        self.builder.asm(assembly, &[left, right, output_pointer])?;
        let value = self.builder.load(Type::U8, output.operand)?;
        self.builder
            .convert(Convert::Zext, Type::I32, value)
            .map(Selected::Runtime)
    }
}

fn emit(
    mut draft: asm::Draft<'_>,
    compare: ScalarCompare,
) -> Result<asm::AssemblyId, &'static str> {
    for number in 0..2 {
        draft.bind(
            asm::Kind::Vector,
            asm::Registers::Fixed(asm::FixedRegister::Vector(number)),
            true,
            asm::Output::None,
            false,
        )?;
    }
    draft.binding(
        asm::Kind::Integer(Type::U8),
        Some(asm::Gpr::Ax),
        false,
        true,
        true,
    )?;
    let (condition, parity) = match compare.predicate {
        ScalarPredicate::Equal => ("sete al", Some("\nsetnp cl\nand al, cl")),
        ScalarPredicate::NotEqual => ("setne al", Some("\nsetp cl\nor al, cl")),
        ScalarPredicate::Less | ScalarPredicate::Greater => ("seta al", None),
        ScalarPredicate::LessEqual | ScalarPredicate::GreaterEqual => ("setae al", None),
    };
    if parity.is_some() {
        draft.bind(
            asm::Kind::Integer(Type::U8),
            asm::Registers::Fixed(asm::FixedRegister::General(asm::Gpr::Cx)),
            false,
            asm::Output::Discard,
            true,
        )?;
    }
    // CPPGM 0.13.4 has no COMI mnemonics. ModRM C1 compares XMM0 with XMM1.
    let prefix = if compare.doubles { "0x66, " } else { "" };
    let opcode = if compare.signaling { "0x2f" } else { "0x2e" };
    draft.text(&format!(".byte {prefix}0x0f, {opcode}, 0xc1\n"))?;
    draft.text(condition)?;
    if let Some(parity) = parity {
        draft.text(parity)?;
    }
    draft.finish_memory(
        asm::SIDE_EFFECT,
        asm::MXCSR_CONTROL,
        asm::FLAGS | asm::MXCSR_STATUS,
        false,
        asm::Memory::None,
    )
}
