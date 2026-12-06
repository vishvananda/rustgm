//! Volatile transfers retain the selected object's storage and access direction.
use super::{Context, Representation};
use crate::lower::address::Address;
use crate::{
    lowir::{
        builder::Builder,
        program::{Function, MemorySpan, Operand, Terminator, Value},
        vocabulary::{Binary, Predicate, Type},
    },
    support::intrinsics::Intrinsic,
};

impl Context<'_> {
    pub(super) fn volatile_body(
        intrinsic: Intrinsic,
        representation: Representation,
    ) -> Result<Function, &'static str> {
        if !intrinsic.is_volatile() {
            return Err("invalid volatile shim identity");
        }
        let mut builder = Builder::default();
        let entry = builder.block()?;
        builder.enter(entry)?;
        let writing = intrinsic.writes_pointer();
        let raw = Operand::Parameter(0);
        let result = match representation {
            Representation::Scalar(Type::Void) => None,
            Representation::Scalar(ty) => scalar_transfer(&mut builder, ty, raw, writing)?,
            Representation::ScalarObject(storage)
                if u64::from(storage.ty.bits().div_ceil(8)) == storage.bytes =>
            {
                scalar_transfer(&mut builder, storage.ty, raw, writing)?
            }
            Representation::ScalarObject(storage) => {
                let scratch = builder.object_slot(storage.span())?;
                let pointer = Operand::Slot(scratch);
                if writing {
                    builder.store(
                        Value {
                            ty: storage.ty,
                            operand: Operand::Parameter(1),
                        },
                        pointer,
                    )?;
                    copy_volatile_image(&mut builder, pointer, raw, storage.span(), true)?;
                    None
                } else {
                    copy_volatile_image(&mut builder, raw, pointer, storage.span(), false)?;
                    Some(builder.load(storage.ty, pointer)?)
                }
            }
            Representation::Object(span) => {
                // The indirect Rust ABI supplies an owned input snapshot for a
                // write and a fresh result destination for a read.
                copy_volatile_image(&mut builder, Operand::Parameter(1), raw, span, writing)?;
                None
            }
        };
        builder.terminate(Terminator::Return(result))?;
        builder.finish()
    }
}

fn scalar_transfer(
    builder: &mut Builder,
    ty: Type,
    address: Operand,
    writing: bool,
) -> Result<Option<Value>, &'static str> {
    if writing {
        builder.volatile_store(
            Value {
                ty,
                operand: Operand::Parameter(1),
            },
            address,
        )?;
        Ok(None)
    } else {
        builder.volatile_load(ty, address).map(Some)
    }
}

pub(in crate::lower) fn copy_volatile_image(
    builder: &mut Builder,
    source: Operand,
    destination: Operand,
    span: MemorySpan,
    writing: bool,
) -> Result<(), &'static str> {
    if span.bytes == 0 {
        return Ok(());
    }
    let source = Address {
        operand: source,
        align: span.align,
    }
    .pointer(builder)?;
    let destination = Address {
        operand: destination,
        align: span.align,
    }
    .pointer(builder)?;
    let alignment = u64::from(span.align).min(1_u64 << span.bytes.trailing_zeros());
    let lane = match alignment {
        1 => Type::U8,
        2 => Type::U16,
        4 => Type::U32,
        _ => Type::I64,
    };
    let count = builder.integer(
        Type::I64,
        u128::from(span.bytes) / u128::from(lane.bits() / 8),
    )?;
    let cursor = Operand::Slot(builder.slot(Type::I64)?);
    let zero = builder.integer(Type::I64, 0)?;
    builder.store(zero, cursor)?;
    let header = builder.block()?;
    let transfer = builder.block()?;
    let done = builder.block()?;
    builder.terminate(Terminator::Jump(header))?;
    builder.enter(header)?;
    let offset = builder.load(Type::I64, cursor)?;
    let active = builder.compare(Predicate::Ult, offset, count)?;
    builder.terminate(Terminator::Branch {
        condition: active.operand,
        yes: transfer,
        no: done,
    })?;
    builder.enter(transfer)?;
    let from = builder.index(lane, source, offset)?;
    let to = builder.index(lane, destination, offset)?;
    if writing {
        let value = builder.load(lane, from.operand)?;
        builder.volatile_store(value, to.operand)?;
    } else {
        let value = builder.volatile_load(lane, from.operand)?;
        builder.store(value, to.operand)?;
    }
    let one = builder.integer(Type::I64, 1)?;
    let next = builder.binary(Binary::Add, offset, one)?;
    builder.store(next, cursor)?;
    builder.terminate(Terminator::Jump(header))?;
    builder.enter(done)
}
