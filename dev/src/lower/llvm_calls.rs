//! Reached LLVM calls use validated typed shims, never an unresolved native symbol.
mod xstate;

use super::{
    bit_kernels,
    context::{Context, Representation},
};
use crate::{
    lowir::{
        asm,
        builder::Builder,
        program::{Operand, SymbolId, Terminator, Value},
        vocabulary::Type,
    },
    sema::foreign::Function,
    support::llvm_symbols::{Intrinsic, Operation, X86Control},
    types::{Kind, Primitive, TypeId, callable::Convention, instance::Instance},
};
fn direct_x86_call_required(operation: Operation) -> Option<&'static str> {
    Some(match operation {
        Operation::Avx2Gather(_) | Operation::Avx512IndexedMemory(_) => {
            "LLVM x86 indexed memory requires its actual direct call"
        }
        Operation::FloatingCompare(_)
        | Operation::VectorMask(_)
        | Operation::ScalarMaskCompare(_) => {
            "LLVM floating comparison requires its actual direct call"
        }
        Operation::IntegerFloat(_) | Operation::FloatInteger(_) => {
            "LLVM rounded packed conversion requires its actual direct call"
        }
        Operation::GprConversion(_) => "LLVM scalar GPR conversion requires its actual direct call",
        Operation::FloatCast(_) => "LLVM floating conversion requires its actual direct call",
        Operation::Bfloat(_) => "LLVM BF16 requires its actual direct call",
        Operation::FloatTransform(_) | Operation::FloatFixup(_) => {
            "LLVM masked FP transform requires its actual direct call"
        }
        Operation::RoundedMath(_) => "LLVM rounded FP arithmetic requires its actual direct call",
        Operation::FusedMath(_) | Operation::ComplexHalf(_) => {
            "LLVM fused or complex arithmetic requires its actual direct call"
        }
        Operation::FloatingExtremum { .. } => {
            "LLVM x86 minimum or maximum requires its actual direct call"
        }
        Operation::FloatingApproximation { .. } => {
            "LLVM x86 reciprocal approximation requires its actual direct call"
        }
        Operation::FloatingImmediate { .. }
        | Operation::MinimumWordPosition
        | Operation::PackedTest { .. }
        | Operation::FloatingTest { .. } => {
            "LLVM SSE4.1 or AVX operation requires its actual direct call"
        }
        Operation::IntegerMask(_) => "LLVM AVX-512 integer mask requires its actual direct call",
        Operation::EvexInteger(_) => "LLVM EVEX integer operation requires its actual direct call",
        Operation::PackedInteger(_) => {
            "LLVM packed integer operation requires its actual direct call"
        }
        Operation::PackedShift(_) => "LLVM packed shift requires its actual direct call",
        Operation::PackedShuffle(_) => "LLVM packed shuffle requires its actual direct call",
        Operation::SlidingSad { .. } => {
            "LLVM sliding absolute differences require their actual direct call"
        }
        Operation::ProcessorRead(_) => "LLVM x86 processor reads require their actual direct call",
        Operation::ReadXcr => "LLVM XGETBV requires its actual direct call",
        Operation::BitManipulation { .. } => {
            "LLVM x86 bit manipulation requires its actual direct call"
        }
        Operation::Carry { .. } => "LLVM x86 carry arithmetic requires its actual direct call",
        Operation::TwoTablePermute(_) => {
            "LLVM x86 two-table permutation requires its actual direct call"
        }
        Operation::MaskedCompaction(_) => {
            "LLVM x86 masked compression or expansion requires its actual direct call"
        }
        Operation::MaskedNarrowing(_) => {
            "LLVM x86 masked narrowing requires its actual direct call"
        }
        Operation::DotProduct(_) => "LLVM x86 dot product requires its actual direct call",
        Operation::TernaryLogic { .. } => "LLVM x86 ternary logic requires its actual direct call",
        Operation::PackedCrypto(_) | Operation::Galois(..) | Operation::HashRounds(_) => {
            "LLVM x86 packed cryptography requires its actual direct call"
        }
        _ => return None,
    })
}

impl Context<'_> {
    pub(super) fn demand_llvm(
        &mut self,
        instance: Instance,
        function: Function,
        intrinsic: Intrinsic,
    ) -> Result<SymbolId, &'static str> {
        if let Some(&symbol) = self.intrinsic_symbols.get(&instance) {
            return Ok(symbol);
        }
        if intrinsic.operation == Operation::Unsupported {
            return Err("selected LLVM intrinsic operation is not implemented");
        }
        if let Some(reason) = direct_x86_call_required(intrinsic.operation) {
            return Err(reason);
        }
        if let Operation::X86Control(control) = intrinsic.operation {
            return self.demand_x86_control(instance, function, control);
        }
        if let Operation::X86State(state) = intrinsic.operation {
            return self.demand_x86_state(instance, function, state);
        }
        let Some(Kind::Function {
            parameters,
            result,
            convention,
            ..
        }) = self.types.kind(function.signature)
        else {
            return Err("LLVM intrinsic has no selected function signature");
        };
        let parameters = self
            .types
            .list(parameters)
            .ok_or("missing LLVM intrinsic parameter types")?;
        if convention.variadic || parameters.len() != 1 {
            return Err("LLVM scalar unary intrinsic signature mismatch");
        }
        let input = self.types.storage_head(parameters[0])?;
        let result = self.types.storage_head(result)?;
        let width = |ty| match self.types.kind(ty) {
            Some(Kind::Primitive(primitive)) => primitive.integer().map(|(_, bits)| bits),
            _ => None,
        };
        if width(input) != Some(intrinsic.bits) || width(result) != Some(intrinsic.bits) {
            return Err("LLVM unary intrinsic width differs from its selected signature");
        }
        let Representation::Scalar(input) = self.representation(input)? else {
            return Err("LLVM unary intrinsic lacks a scalar input representation");
        };
        let Representation::Scalar(result) = self.representation(result)? else {
            return Err("LLVM unary intrinsic lacks a scalar result representation");
        };
        self.reserve_shim()?;
        let signature = self.signature(function.signature)?;
        let body = bit_kernels::build(intrinsic.operation, input, result, intrinsic.bits)?;
        let symbol = self.output.declare(
            self.internal_name(format!("rg.llvm.unary.t{}", instance.ty().0))?,
            signature,
            false,
        )?;
        self.output.define(symbol, body)?;
        self.intrinsic_symbols.insert(instance, symbol);
        Ok(symbol)
    }
    fn demand_x86_control(
        &mut self,
        instance: Instance,
        function: Function,
        control: X86Control,
    ) -> Result<SymbolId, &'static str> {
        let has_operand = control_operand(self.types, function.signature, control)?;
        self.reserve_shim()?;
        let mut builder = Builder::default();
        let entry = builder.block()?;
        builder.enter(entry)?;
        let mut assembly = self.output.assembly()?;
        let instruction = control.instruction();
        if has_operand {
            assembly.operand(asm::Kind::Pointer)?;
        }
        control_clobbers(&mut assembly, control)?;
        assembly.text(instruction)?;
        if has_operand {
            assembly.text(match control {
                X86Control::FlushCacheLine { .. } => " BYTE PTR [",
                X86Control::LoadMxcsr | X86Control::StoreMxcsr => " DWORD PTR [",
                // The opcode alone sets the 512-byte FXSR area width.
                _ => " [",
            })?;
            assembly.operand_use(0)?;
            assembly.text("]")?;
        }
        let mxcsr = asm::MXCSR_STATUS | asm::MXCSR_CONTROL;
        let (reads, writes, memory) = match control {
            X86Control::LoadMxcsr | X86Control::RestoreFxState { .. } => {
                (0, mxcsr, asm::Memory::ReadOnly)
            }
            X86Control::StoreMxcsr | X86Control::SaveFxState { .. } => {
                (mxcsr, 0, asm::Memory::ReadWrite)
            }
            X86Control::ZeroVectors | X86Control::ZeroVectorUpper => (0, 0, asm::Memory::None),
            _ => (0, 0, asm::Memory::ReadWrite),
        };
        let assembly = assembly.finish_memory(asm::SIDE_EFFECT, reads, writes, false, memory)?;
        let arguments = has_operand.then_some(Value {
            ty: Type::Ptr,
            operand: Operand::Parameter(0),
        });
        builder.asm(assembly, arguments.as_slice())?;
        builder.terminate(Terminator::Return(None))?;
        let signature = self.signature(function.signature)?;
        let symbol = self.output.declare(
            self.internal_name(format!("rg.llvm.{instruction}.t{}", instance.ty().0))?,
            signature,
            false,
        )?;
        self.output.define(symbol, builder.finish()?)?;
        self.intrinsic_symbols.insert(instance, symbol);
        Ok(symbol)
    }
}

fn control_clobbers(
    assembly: &mut asm::Draft<'_>,
    control: X86Control,
) -> Result<(), &'static str> {
    if matches!(
        control,
        X86Control::ZeroVectors | X86Control::ZeroVectorUpper | X86Control::RestoreFxState { .. }
    ) {
        // LowIR tracks vector aliases by register. A partial write
        // conservatively invalidates the entire register for allocation.
        for number in 0..16 {
            assembly.bind(
                asm::Kind::Vector,
                asm::Registers::Fixed(asm::FixedRegister::Vector(number)),
                false,
                asm::Output::Discard,
                true,
            )?;
        }
    }
    if matches!(control, X86Control::RestoreFxState { .. }) {
        for number in 0..8 {
            assembly.clobber(asm::Clobber::X87(number))?;
            assembly.clobber(asm::Clobber::Mmx(number))?;
        }
    }
    Ok(())
}

fn control_operand(
    types: &crate::types::Store,
    signature: TypeId,
    control: X86Control,
) -> Result<bool, &'static str> {
    let parameters = match types.kind(signature) {
        Some(Kind::Function {
            bound_regions: 0,
            parameters,
            result: TypeId::UNIT,
            convention: Convention::C | Convention::UNADJUSTED,
            ..
        }) => types.list(parameters),
        _ => None,
    };
    match (control.pointer_mutability(), parameters) {
        (None, Some([])) => Ok(false),
        (Some(mutable), Some(&[parameter]))
            if types.kind(parameter)
                == Some(Kind::Pointer {
                    mutable,
                    pointee: TypeId::primitive(match control {
                        X86Control::LoadMxcsr | X86Control::StoreMxcsr => Primitive::I8,
                        _ => Primitive::U8,
                    }),
                }) =>
        {
            Ok(true)
        }
        _ if control == X86Control::Pause => {
            Err("LLVM x86 pause requires a fixed foreign signature with no inputs or result")
        }
        _ => Err("LLVM x86 control instruction differs from its fixed foreign signature"),
    }
}
