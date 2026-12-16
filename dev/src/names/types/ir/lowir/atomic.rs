use super::aggregates::Address;
use super::model::{AtomicKind, Binary, Cmp, Convert, Inst};
use super::{
    AtomicInstance, BlockId, Builder, Callee, End, Lower, Memory, Operand, Primitive, Procedure,
    Shape, Slot, Symbol, Ty, TypeId, ValueId, primitive,
};
use super::{Missing, Result};
use crate::names::external::AtomicOp;
use crate::names::source_bindings::SourceAtomic;

impl Lower<'_> {
    pub(super) fn inline_atomic(
        &mut self,
        instance: AtomicInstance,
        (output, result): (ValueId, TypeId),
        args: &[ValueId],
        build: &mut Builder,
    ) -> Result<Option<Operand>> {
        let source = instance
            .intrinsic
            .atomic()
            .ok_or(Missing("atomic operation"))?;
        let [order, failure] = instance.orders;
        let (operation, signed) = match source {
            SourceAtomic::Fence { signal } => {
                build.body.insts.push(Inst::AtomicFence { order, signal });
                return Ok(None);
            }
            SourceAtomic::Memory(operation) => (operation, false),
            SourceAtomic::Extremum { operation, signed } => (operation, signed),
        };
        let ty = if let Some(kind) = instance.integer {
            primitive(Primitive::Integer(kind))
                .ok_or(Missing("atomic integer type"))?
                .0
        } else {
            Ty::Ptr
        };
        let input = |index: usize| self.operand(*args.get(index).ok_or(Missing("atomic operand"))?);
        let pointer = input(0)?;
        if operation.exchange() {
            let scratch = build.slot(ty);
            build.store(ty, input(1)?, scratch);
            let expected = build.memory_address(Memory::Slot(scratch));
            let desired = input(2)?;
            let changed = build
                .atomic(
                    ty,
                    pointer,
                    order,
                    AtomicKind::CompareExchange {
                        expected,
                        desired,
                        failure,
                    },
                )
                .ok_or(Missing("atomic result"))?;
            let changed = build.convert(Convert::TruncExact, Ty::I1, Ty::I64, changed);
            let observed = build.load(ty, scratch);
            let layout = self
                .object_layout(result)
                .ok_or(Missing("atomic result layout"))?;
            let slot = build.object(layout.size, layout.align());
            let target = Address::slot(slot, layout.align());
            let payload = target.offset(build, self.layouts.tuple_offset(result, 0));
            let flag = target.offset(build, self.layouts.tuple_offset(result, 1));
            build.store_memory(ty, observed, payload.memory);
            build.store_memory(Ty::I1, changed, flag.memory);
            self.objects.insert(output, slot);
            return Ok(None);
        }
        let value = args.get(1).map(|&id| self.operand(id)).transpose()?;
        let ptr_arithmetic = ty == Ty::Ptr && source.type_parameters() == 2;
        let stored = if ptr_arithmetic { Ty::I64 } else { ty };
        let scratch = needs_retry(operation, stored).then(|| build.slot(stored));
        let result = memory_atomic(
            build,
            (operation, stored, signed),
            (pointer, value),
            order,
            scratch,
        )?;
        Ok(if ptr_arithmetic {
            result.map(|address| build.copy(Ty::Ptr, address))
        } else {
            result
        })
    }

    pub(super) fn atomic_procedure(
        &mut self,
        symbol: Symbol,
        function: TypeId,
        op: AtomicOp,
    ) -> Result<Procedure> {
        let signature = self.signature(function)?;
        let mut build = Builder::new(2);
        if op.exchange() {
            let Shape::Function { result, .. } = self.source.types.get(function) else {
                return Err(Missing("atomic function signature").into());
            };
            self.compare_exchange(&mut build, result)?;
        } else {
            dispatch(&mut build, op)?;
        }
        build.end(End::Jump(BlockId::new(1)));
        build.current = BlockId::new(1);
        build.call(
            Callee::Direct(Symbol::Abort),
            self.abort.ok_or(Missing("atomic abort signature"))?,
            Ty::Void,
            [],
        );
        build.end(End::Unreachable);
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }

    fn compare_exchange(&self, build: &mut Builder, result: TypeId) -> Result<()> {
        let Shape::Aggregate(_, nominal, ..) = self.source.types.get(result) else {
            return Err(Missing("exchange result type").into());
        };
        let aggregates = &self.source.aggregates;
        let first = aggregates.nominals[nominal as usize].variants.start;
        let fields =
            [first, first + 1].map(|variant| aggregates.variants[variant as usize].fields.start);
        let layout = self
            .layouts
            .get(result)
            .ok_or(Missing("exchange result layout"))?;
        let tag = layout
            .tag
            .and_then(|kind| primitive(Primitive::Integer(kind)))
            .ok_or(Missing("exchange result discriminant"))?
            .0;
        let slot = build.slot(Ty::U32);
        build.store(Ty::U32, Operand::parameter(2), slot);
        let expected = build.memory_address(Memory::Slot(slot));
        for (success, order) in AtomicOp::LOWIR_ORDER.into_iter().enumerate() {
            for failure in [0, 2, 4] {
                let success_match = order_match(build, Operand::parameter(4), success);
                let failure_match = order_match(build, Operand::parameter(5), failure);
                let both = build.binary(Binary::And, Ty::I64, success_match, failure_match);
                let next = arm(build, both);
                let changed = build
                    .atomic(
                        Ty::U32,
                        Operand::parameter(1),
                        order,
                        AtomicKind::CompareExchange {
                            expected,
                            desired: Operand::parameter(3),
                            failure: AtomicOp::LOWIR_ORDER[failure],
                        },
                    )
                    .ok_or(Missing("atomic result"))?;
                let observed = build.load(Ty::U32, slot);
                let applied = build.allocate_block();
                let rejected = build.allocate_block();
                build.end(End::Branch(changed, applied, rejected));
                for (index, block) in [applied, rejected].into_iter().enumerate() {
                    build.current = block;
                    let target = Operand::parameter(0);
                    let variant = build.int(index as u128);
                    build.store_memory(tag, variant, Memory::Pointer(target));
                    let offset = build.int(self.layouts.field_offset(result, fields[index]).into());
                    let payload = build.byte_index(target, offset);
                    build.store_memory(Ty::U32, observed, Memory::Pointer(payload));
                    build.end(End::Return(None));
                }
                build.current = next;
            }
        }

        Ok(())
    }
}

fn dispatch(build: &mut Builder, op: AtomicOp) -> Result<()> {
    use AtomicOp::Load;
    let source = Operand::parameter(0);
    let value = Operand::parameter(1);
    let ordering = Operand::parameter(if op == Load { 1 } else { 2 });
    let scratch = needs_retry(op, Ty::U32).then(|| build.slot(Ty::U32));
    for (index, order) in AtomicOp::LOWIR_ORDER.into_iter().enumerate() {
        if !op.valid_order(index, false) {
            continue;
        }
        let condition = order_match(build, ordering, index);
        let next = arm(build, condition);
        let result = memory_atomic(
            build,
            (op, Ty::U32, false),
            (source, Some(value)),
            order,
            scratch,
        )?;
        build.end(End::Return(result));
        build.current = next;
    }

    Ok(())
}

fn needs_retry(op: AtomicOp, ty: Ty) -> bool {
    use AtomicOp::{FetchAnd, FetchMax, FetchMin, FetchNand, FetchOr, FetchXor, Load};
    // CPPGM's 128-bit load and compare-exchange use cmpxchg16b.
    // Its native exchange and add-fetch only update one word at that width.
    op != Load
        && (ty == Ty::I128
            || matches!(
                op,
                FetchAnd | FetchOr | FetchXor | FetchNand | FetchMin | FetchMax
            ))
}

fn memory_atomic(
    build: &mut Builder,
    (operation, ty, signed): (AtomicOp, Ty, bool),
    (pointer, value): (Operand, Option<Operand>),
    order: u8,
    scratch: Option<Slot>,
) -> Result<Option<Operand>> {
    use AtomicOp::{FetchAdd, FetchSub, Load, Store, Swap};
    if operation == Load {
        return Ok(build.atomic(ty, pointer, order, AtomicKind::Load));
    }
    let value = value.ok_or(Missing("atomic update operand"))?;
    if let Some(scratch) = scratch {
        let old = retry_update(
            build,
            (operation, ty, signed),
            scratch,
            (pointer, value),
            order,
        )?;
        return Ok((operation != Store).then_some(old));
    }
    Ok(match operation {
        Store => build.atomic(ty, pointer, order, AtomicKind::Store(value)),
        Swap => build.atomic(ty, pointer, order, AtomicKind::Exchange(value)),
        FetchAdd => {
            let updated = build
                .atomic(ty, pointer, order, AtomicKind::AddFetch(value))
                .ok_or(Missing("atomic result"))?;
            Some(build.binary(Binary::Sub, ty, updated, value))
        }
        FetchSub => {
            let zero = build.int(0);
            let delta = build.binary(Binary::Sub, ty, zero, value);
            let updated = build
                .atomic(ty, pointer, order, AtomicKind::AddFetch(delta))
                .ok_or(Missing("atomic result"))?;
            Some(build.binary(Binary::Add, ty, updated, value))
        }
        _ => return Err(Missing("atomic update operation").into()),
    })
}

fn arm(build: &mut Builder, condition: Operand) -> BlockId {
    let selected = build.allocate_block();
    let next = build.allocate_block();
    build.end(End::Branch(condition, selected, next));
    build.current = selected;
    next
}

fn order_match(build: &mut Builder, ordering: Operand, rust_order: usize) -> Operand {
    let rust_order = build.int(rust_order as u128);
    build.cmp(Cmp::Eq, Ty::U8, ordering, rust_order)
}

fn retry_update(
    build: &mut Builder,
    (op, ty, signed): (AtomicOp, Ty, bool),
    scratch: Slot,
    (source, value): (Operand, Operand),
    order: u8,
) -> Result<Operand> {
    use AtomicOp::{
        FetchAdd, FetchAnd, FetchMax, FetchMin, FetchNand, FetchOr, FetchSub, FetchXor, Store, Swap,
    };
    let observed = build
        .atomic(ty, source, 0, AtomicKind::Load)
        .ok_or(Missing("atomic result"))?;
    build.store(ty, observed, scratch);
    let expected = build.memory_address(Memory::Slot(scratch));
    let retry = build.allocate_block();
    let done = build.allocate_block();
    build.end(End::Jump(retry));
    build.current = retry;
    // Compare-exchange updates this one scratch location after failure.
    let old = build.load(ty, scratch);
    let desired = match op {
        Store | Swap => value,
        FetchAdd => build.binary(Binary::Add, ty, old, value),
        FetchSub => build.binary(Binary::Sub, ty, old, value),
        FetchAnd => build.binary(Binary::And, ty, old, value),
        FetchOr => build.binary(Binary::Or, ty, old, value),
        FetchXor => build.binary(Binary::Xor, ty, old, value),
        FetchNand => {
            let both = build.binary(Binary::And, ty, old, value);
            let mask = build.int(u128::MAX >> (128 - ty.width()));
            build.binary(Binary::Xor, ty, both, mask)
        }
        FetchMin | FetchMax => {
            let comparison = match (op == FetchMin, signed) {
                (true, true) => Cmp::Gt,
                (true, false) => Cmp::UGt,
                (false, true) => Cmp::Lt,
                (false, false) => Cmp::ULt,
            };
            let replace = build.cmp(comparison, ty, old, value);
            let bit = match ty {
                Ty::I64 => replace,
                Ty::I128 => build.convert(Convert::ZExt, ty, Ty::I64, replace),
                _ => build.convert(Convert::TruncExact, ty, Ty::I64, replace),
            };
            let zero = build.int(0);
            let mask = build.binary(Binary::Sub, ty, zero, bit);
            let difference = build.binary(Binary::Xor, ty, old, value);
            let difference = build.binary(Binary::And, ty, difference, mask);
            build.binary(Binary::Xor, ty, old, difference)
        }
        _ => return Err(Missing("atomic update operation").into()),
    };
    let matched = build
        .atomic(
            ty,
            source,
            order,
            AtomicKind::CompareExchange {
                expected,
                desired,
                failure: 0,
            },
        )
        .ok_or(Missing("atomic result"))?;
    build.end(End::Branch(matched, done, retry));
    build.current = done;
    Ok(old)
}
