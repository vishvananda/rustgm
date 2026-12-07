//! Extended state instructions consume a mask in EDX:EAX and a checked pointer or XCR index.
use super::{
    Builder, Context, Convention, Function, Instance, Kind, Operand, Primitive, SymbolId,
    Terminator, Type, TypeId, Value, asm,
};
use crate::support::llvm_symbols::X86State;

impl Context<'_> {
    pub(super) fn demand_x86_state(
        &mut self,
        instance: Instance,
        function: Function,
        state: X86State,
    ) -> Result<SymbolId, &'static str> {
        let restore = matches!(
            state,
            X86State::Restore { .. } | X86State::SupervisorRestore { .. }
        );
        let control = state == X86State::WriteXcr;
        check_signature(self.types, function.signature, restore, control)?;
        self.reserve_shim()?;
        let assembly = make_assembly(self.output.assembly()?, state, restore, control)?;
        let mut builder = Builder::default();
        let block = builder.block()?;
        builder.enter(block)?;
        let address = Value {
            ty: if control { Type::U32 } else { Type::Ptr },
            operand: Operand::Parameter(0),
        };
        let high = Value {
            ty: Type::U32,
            operand: Operand::Parameter(1),
        };
        let low = Value {
            ty: Type::U32,
            operand: Operand::Parameter(2),
        };
        builder.asm(assembly, &[address, low, high])?;
        builder.terminate(Terminator::Return(None))?;
        let signature = self.signature(function.signature)?;
        let symbol = self.output.declare(
            self.internal_name(format!(
                "rg.llvm.{}.t{}",
                state.instruction(),
                instance.ty().0
            ))?,
            signature,
            false,
        )?;
        self.output.define(symbol, builder.finish()?)?;
        self.intrinsic_symbols.insert(instance, symbol);
        Ok(symbol)
    }
}

fn check_signature(
    types: &crate::types::Store,
    signature: TypeId,
    restore: bool,
    control: bool,
) -> Result<(), &'static str> {
    const INVALID: &str = "LLVM extended-state operation differs from its actual signature";
    let Some(Kind::Function {
        bound_regions: 0,
        parameters,
        result: TypeId::UNIT,
        unsafe_: true,
        convention: Convention::UNADJUSTED,
    }) = types.kind(signature)
    else {
        return Err(INVALID);
    };
    let Some(&[operand, high, low]) = types.list(parameters) else {
        return Err(INVALID);
    };
    let expected = if control {
        Kind::Primitive(Primitive::U32)
    } else {
        Kind::Pointer {
            mutable: !restore,
            pointee: TypeId::primitive(Primitive::U8),
        }
    };
    if types.kind(operand) != Some(expected)
        || [high, low] != [TypeId::primitive(Primitive::U32); 2]
    {
        return Err(INVALID);
    }
    Ok(())
}

fn make_assembly(
    mut draft: asm::Draft<'_>,
    state: X86State,
    restore: bool,
    control: bool,
) -> Result<asm::AssemblyId, &'static str> {
    let word = asm::Kind::Integer(Type::U32);
    if control {
        draft.binding(word, Some(asm::Gpr::Cx), true, false, false)?;
    } else {
        draft.operand(asm::Kind::Pointer)?;
    }
    draft.binding(word, Some(asm::Gpr::Ax), true, false, false)?;
    draft.binding(word, Some(asm::Gpr::Dx), true, false, false)?;
    if restore {
        restore_clobbers(&mut draft)?;
    }
    draft.text(state.instruction())?;
    if !control {
        draft.text(" [")?;
        draft.operand_use(0)?;
        draft.text("]")?;
    }
    let mxcsr = asm::MXCSR_CONTROL | asm::MXCSR_STATUS;
    let (reads, writes) = if control {
        (0, 0)
    } else if restore {
        (0, mxcsr)
    } else {
        (mxcsr, 0)
    };
    draft.finish_memory(
        asm::SIDE_EFFECT,
        reads,
        writes,
        false,
        asm::Memory::ReadWrite,
    )
}

fn restore_clobbers(draft: &mut asm::Draft<'_>) -> Result<(), &'static str> {
    // The requested state mask is dynamic. Account for every bank a restore
    // can write. Discarded outputs do not issue vector or mask transfers.
    for number in 0..32 {
        draft.bind(
            asm::Kind::Vector,
            asm::Registers::Fixed(asm::FixedRegister::Vector(number)),
            false,
            asm::Output::Discard,
            true,
        )?;
    }
    for number in 0..8 {
        draft.bind(
            asm::Kind::Mask(Type::U16),
            asm::Registers::Fixed(asm::FixedRegister::Mask(number)),
            false,
            asm::Output::Discard,
            true,
        )?;
        draft.clobber(asm::Clobber::X87(number))?;
        draft.clobber(asm::Clobber::Mmx(number))?;
        draft.clobber(asm::Clobber::Tile(number))?;
    }
    Ok(())
}
