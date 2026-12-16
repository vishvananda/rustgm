use super::model::{Binary, Cmp, Convert};
use super::references::{store_wide, store_wide_with};
use super::{Address, BinaryOp, Builder, Lower, Operand, Shape, Slot, Ty, TypeId, ValueId};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;

impl Lower<'_> {
    pub(super) fn raw_pointer_metadata(
        &mut self,
        output: ValueId,
        result: TypeId,
        input: ValueId,
        build: &mut Builder,
    ) -> Option<Operand> {
        if result == crate::names::types::store::UNIT {
            return None;
        }
        let slot = self.objects[&input];
        let metadata = Address::slot(slot, 8).offset(build, 8).memory;
        if self.object_layout(result).is_some() {
            let value = build.load_memory(Ty::Ptr, metadata);
            let output_slot = build.object(8, 8);
            build.store(Ty::Ptr, value, output_slot);
            self.objects.insert(output, output_slot);
            None
        } else {
            Some(build.load_memory(self.ty(result).0, metadata))
        }
    }

    pub(super) fn raw_pointer_from_parts(
        &mut self,
        output: ValueId,
        result: TypeId,
        (data, metadata): (ValueId, ValueId),
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        let data = self.values[data.index()].ok_or(Missing("scalar operand"))?;
        if !self.wide_pointer(result) {
            return Ok(Some(data));
        }
        let (word, ty) = if let Some(&slot) = self.objects.get(&metadata) {
            (build.load(Ty::Ptr, slot), Ty::Ptr)
        } else {
            (
                self.values[metadata.index()].ok_or(Missing("scalar operand"))?,
                Ty::I64,
            )
        };
        let slot = build.object(16, 8);
        store_wide_with(slot, data, word, ty, build);
        self.objects.insert(output, slot);
        Ok(None)
    }

    pub(super) fn cast_raw_pointer(
        &mut self,
        from: TypeId,
        to: TypeId,
        input: ValueId,
        result: ValueId,
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        let target_wide = self.wide_pointer(to);
        if let Some(to_target) = self.source.pointer_target(to)
            && let Some((_, bounds)) = self.source.object_tail(to_target)
        {
            let from_target = self
                .source
                .pointer_target(from)
                .ok_or(Missing("raw pointer target"))?;
            let (address, previous) = if self.wide_pointer(from) {
                let slot = self.objects[&input];
                if self
                    .source
                    .object_tail(from_target)
                    .is_some_and(|(_, source)| source == bounds)
                {
                    self.objects.insert(result, slot);
                    return Ok(None);
                }
                let address = build.load(Ty::Ptr, slot);
                let metadata = Address::slot(slot, 8).offset(build, 8);
                (address, Some(build.load_memory(Ty::Ptr, metadata.memory)))
            } else {
                (
                    self.values[input.index()].ok_or(Missing("scalar operand"))?,
                    None,
                )
            };
            let table = self.object_metadata(from_target, to_target, bounds, previous, build)?;
            let slot = build.object(16, 8);
            store_wide_with(slot, address, table, Ty::Ptr, build);
            self.objects.insert(result, slot);
            return Ok(None);
        }
        if self.wide_pointer(from) {
            let slot = self.objects[&input];
            if target_wide {
                self.objects.insert(result, slot);
                return Ok(None);
            }
            return Ok(Some(load_wide_pointer(build, slot).0));
        }

        let address = self.values[input.index()].ok_or(Missing("scalar operand"))?;
        if !target_wide {
            return Ok(Some(address));
        }
        let (Shape::Pointer(_, pointee) | Shape::Reference(_, _, pointee)) =
            self.source.types.get(from)
        else {
            unreachable!();
        };
        let length = self
            .source
            .aggregates
            .tail_array_length(&self.source.types, pointee)
            .ok_or(Missing("unsized tail array length"))?;
        let slot = build.object(16, 8);
        let length = build.int(length.into());
        store_wide(slot, address, length, build);
        self.objects.insert(result, slot);
        Ok(None)
    }

    pub(super) fn compare_wide_pointers(
        &self,
        op: BinaryOp,
        left: ValueId,
        right: ValueId,
        build: &mut Builder,
    ) -> Operand {
        let (left, len_left) = load_wide_pointer(build, self.objects[&left]);
        let (right, len_right) = load_wide_pointer(build, self.objects[&right]);
        let cmp = match op {
            BinaryOp::Eq => Cmp::Eq,
            BinaryOp::Ne => Cmp::Ne,
            BinaryOp::Lt => Cmp::ULt,
            BinaryOp::Le => Cmp::ULe,
            BinaryOp::Gt => Cmp::UGt,
            BinaryOp::Ge => Cmp::UGe,
            _ => unreachable!(),
        };
        let metadata = build.cmp(cmp, Ty::I64, len_left, len_right);
        let flag = match op {
            BinaryOp::Eq | BinaryOp::Ne => {
                let address = build.cmp(cmp, Ty::Ptr, left, right);
                let op = if op == BinaryOp::Eq {
                    Binary::And
                } else {
                    Binary::Or
                };
                build.binary(op, Ty::I64, address, metadata)
            }
            _ => {
                let equal = build.cmp(Cmp::Eq, Ty::Ptr, left, right);
                let tied = build.binary(Binary::And, Ty::I64, equal, metadata);
                let cmp = if matches!(op, BinaryOp::Lt | BinaryOp::Le) {
                    Cmp::ULt
                } else {
                    Cmp::UGt
                };
                let ordered = build.cmp(cmp, Ty::Ptr, left, right);
                build.binary(Binary::Or, Ty::I64, ordered, tied)
            }
        };
        build.convert(Convert::Trunc, Ty::I1, Ty::I64, flag)
    }
}

fn load_wide_pointer(build: &mut Builder, slot: Slot) -> (Operand, Operand) {
    let pointer = build.load(Ty::Ptr, slot);
    let metadata = Address::slot(slot, 8).offset(build, 8);
    (pointer, build.load_memory(Ty::I64, metadata.memory))
}
