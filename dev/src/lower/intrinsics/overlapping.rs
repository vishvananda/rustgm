//! Byte transfers select direction, with volatile effects kept at every raw access.
#[cfg(test)]
#[path = "../../../tests/invariants/overlapping_shapes.rs"]
mod tests;
use crate::{
    lower::context::{Context, Representation},
    lowir::{
        builder::Builder,
        program::{BlockId, Function, Operand, SlotId, SymbolId, Terminator, Value},
        vocabulary::{Binary, Predicate, Type},
    },
    support::intrinsics::VolatileRange,
    types::{TypeId, instance::Instance},
};

#[derive(Clone, Copy)]
enum Transfer {
    OrdinaryMove,
    Volatile(VolatileRange),
}

impl Transfer {
    const fn may_overlap(self) -> bool {
        matches!(
            self,
            Self::OrdinaryMove | Self::Volatile(VolatileRange::Copy)
        )
    }

    const fn pointers(self) -> (Value, Value) {
        match self {
            Self::OrdinaryMove => (pointer(0), pointer(1)),
            Self::Volatile(_) => (pointer(1), pointer(0)),
        }
    }

    fn byte(self, builder: &mut Builder, index: Value) -> Result<(), &'static str> {
        let (from, to) = self.pointers();
        let destination = builder.index(Type::U8, to, index)?;
        match self {
            Self::OrdinaryMove => {
                let source = builder.index(Type::U8, from, index)?;
                let value = builder.load(Type::U8, source.operand)?;
                builder.store(value, destination.operand)
            }
            Self::Volatile(VolatileRange::Set) => builder.volatile_store(
                Value {
                    ty: Type::U8,
                    operand: Operand::Parameter(1),
                },
                destination.operand,
            ),
            Self::Volatile(VolatileRange::Copy | VolatileRange::CopyNonoverlapping) => {
                let source = builder.index(Type::U8, from, index)?;
                let value = builder.volatile_load(Type::U8, source.operand)?;
                builder.volatile_store(value, destination.operand)
            }
        }
    }
}

impl Context<'_> {
    pub(super) fn overlapping_memory_body(
        representation: Representation,
    ) -> Result<Function, &'static str> {
        let stride = match representation {
            Representation::Scalar(ty) => u64::from(ty.bits() / 8),
            Representation::Object(span) => span.bytes,
            Representation::ScalarObject(storage) => storage.bytes,
        };
        byte_range_body(stride, Transfer::OrdinaryMove)
    }

    pub(in crate::lower) fn demand_source_volatile_range(
        &mut self,
        instance: Instance,
        signature: TypeId,
        range: VolatileRange,
        element: TypeId,
    ) -> Result<SymbolId, &'static str> {
        if let Some(&symbol) = self.intrinsic_symbols.get(&instance) {
            return Ok(symbol);
        }
        let body = byte_range_body(self.layout(element)?.size, Transfer::Volatile(range))?;
        self.install_memory_shim(
            instance,
            signature,
            format!("rg.source.{}.t{}", range.name(), instance.ty().0),
            body,
        )
    }
}

fn byte_range_body(stride: u64, transfer: Transfer) -> Result<Function, &'static str> {
    let mut builder = Builder::default();
    let entry = builder.block()?;
    builder.enter(entry)?;
    if stride == 0 {
        builder.terminate(Terminator::Return(None))?;
        return builder.finish();
    }
    let count = Value {
        ty: Type::I64,
        operand: Operand::Parameter(2),
    };
    if matches!(transfer, Transfer::Volatile(_)) {
        checked_volume(&mut builder, count, stride)?;
    }
    let stride = builder.integer(Type::I64, u128::from(stride))?;
    let bytes = builder.binary(Binary::Mul, count, stride)?;
    let zero = builder.integer(Type::I64, 0)?;
    let empty = builder.compare(Predicate::Eq, bytes, zero)?;
    let done = builder.block()?;
    let choose = builder.block()?;
    builder.terminate(Terminator::Branch {
        condition: empty.operand,
        yes: done,
        no: choose,
    })?;
    builder.enter(choose)?;
    let cursor = builder.slot(Type::I64)?;
    if transfer.may_overlap() {
        let (from, to) = transfer.pointers();
        let backward = builder.compare(Predicate::Ugt, to, from)?;
        let front = builder.block()?;
        let back = builder.block()?;
        builder.terminate(Terminator::Branch {
            condition: backward.operand,
            yes: back,
            no: front,
        })?;
        byte_loop::<false>(&mut builder, front, done, cursor, bytes, transfer)?;
        byte_loop::<true>(&mut builder, back, done, cursor, bytes, transfer)?;
    } else {
        byte_loop::<false>(&mut builder, choose, done, cursor, bytes, transfer)?;
    }
    builder.enter(done)?;
    builder.terminate(Terminator::Return(None))?;
    builder.finish()
}

fn checked_volume(builder: &mut Builder, count: Value, stride: u64) -> Result<(), &'static str> {
    let max_count = builder.integer(Type::I64, u128::from(i64::MAX as u64 / stride))?;
    let overflow = builder.compare(Predicate::Ugt, count, max_count)?;
    let invalid = builder.block()?;
    let prepare = builder.block()?;
    builder.terminate(Terminator::Branch {
        condition: overflow.operand,
        yes: invalid,
        no: prepare,
    })?;
    builder.enter(invalid)?;
    builder.terminate(Terminator::Unreachable)?;
    builder.enter(prepare)
}

const fn pointer(parameter: u32) -> Value {
    Value {
        ty: Type::Ptr,
        operand: Operand::Parameter(parameter),
    }
}
fn byte_loop<const BACKWARD: bool>(
    builder: &mut Builder,
    start: BlockId,
    done: BlockId,
    cursor: SlotId,
    bytes: Value,
    transfer: Transfer,
) -> Result<(), &'static str> {
    builder.enter(start)?;
    let zero = builder.integer(Type::I64, 0)?;
    builder.store(if BACKWARD { bytes } else { zero }, Operand::Slot(cursor))?;
    let header = builder.block()?;
    let body = builder.block()?;
    builder.terminate(Terminator::Jump(header))?;
    builder.enter(header)?;
    let offset = builder.load(Type::I64, Operand::Slot(cursor))?;
    let more = if BACKWARD {
        builder.compare(Predicate::Ne, offset, zero)?
    } else {
        builder.compare(Predicate::Ult, offset, bytes)?
    };
    builder.terminate(Terminator::Branch {
        condition: more.operand,
        yes: body,
        no: done,
    })?;
    builder.enter(body)?;
    let one = builder.integer(Type::I64, 1)?;
    let index = if BACKWARD {
        builder.binary(Binary::Sub, offset, one)?
    } else {
        offset
    };
    transfer.byte(builder, index)?;
    let next = if BACKWARD {
        index
    } else {
        builder.binary(Binary::Add, offset, one)?
    };
    builder.store(next, Operand::Slot(cursor))?;
    builder.terminate(Terminator::Jump(header))
}
