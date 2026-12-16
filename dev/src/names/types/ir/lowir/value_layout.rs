use super::model::{Binary, Cmp, Convert, Unary};
use super::{Address, Builder, Lower, Operand, Ty, TypeId, ValueId};
use crate::names::source_bindings::SourceIntrinsic;
use crate::names::types::ir::lowir::LowerResult;
use crate::names::types::layout::{DynamicLayout, DynamicTail};
use crate::source::Missing;

impl Lower<'_> {
    pub(super) fn layout_query(
        &self,
        operation: SourceIntrinsic,
        ty: TypeId,
        inputs: &[ValueId],
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        use SourceIntrinsic::{SizeOf, SizeOfVal, VariantCount};
        if operation == VariantCount {
            return Ok(build.int(
                self.source
                    .aggregates
                    .variant_count(&self.source.types, ty)
                    .into(),
            ));
        }
        let size = matches!(operation, SizeOf | SizeOfVal);
        if let Some(layout) = self.layouts.get(ty) {
            let value = if size {
                layout.size
            } else {
                u64::from(layout.align())
            };
            return Ok(build.int(value.into()));
        }
        let plan = self
            .layouts
            .dynamic_layout(ty)
            .ok_or(Missing("dynamic layout plan"))?;
        Ok(match plan.tail {
            DynamicTail::Sequence(element) => {
                if !size || element.size == 0 {
                    let (bytes, align) = plan
                        .extend(0, element.align())
                        .ok_or(Missing("aligned tail layout"))?;
                    return Ok(build.int(if size { bytes.into() } else { align.into() }));
                }
                let length = self.layout_metadata(inputs[0], Ty::I64, build);
                let mut bytes = if element.size == 1 {
                    length
                } else {
                    let stride = build.int(element.size.into());
                    build.binary(Binary::Mul, Ty::I64, length, stride)
                };
                let mut align = element.align();
                for prefix in plan.prefixes.iter().rev() {
                    let tail_align = u64::from(align.min(prefix.pack));
                    let offset = prefix.offset.next_multiple_of(tail_align);
                    align = prefix.align.max(
                        u32::try_from(tail_align)
                            .map_err(|_| Missing("representable native alignment"))?,
                    );
                    if offset != 0 {
                        let head = build.int(offset.into());
                        bytes = build.binary(Binary::Add, Ty::I64, head, bytes);
                    }
                    if align > 1 {
                        let step = build.int(u128::from(align));
                        bytes = round_layout(bytes, step, build);
                    }
                }
                bytes
            }
            DynamicTail::Object => {
                let table = self.layout_metadata(inputs[0], Ty::Ptr, build);
                self.layout_from_vtable(plan, size, table, build)
            }
        })
    }

    fn layout_metadata(&self, input: ValueId, ty: Ty, build: &mut Builder) -> Operand {
        let address = Address::slot(self.objects[&input], 8).offset(build, 8);
        build.load_memory(ty, address.memory)
    }

    fn layout_from_vtable(
        &self,
        plan: &DynamicLayout,
        size: bool,
        table: Operand,
        build: &mut Builder,
    ) -> Operand {
        let mut align = self.vtable_layout_word(table, false, build);
        let mut bytes = size.then(|| self.vtable_layout_word(table, true, build));
        for prefix in plan.prefixes.iter().rev() {
            if prefix.pack != u32::MAX {
                align = alignment_bound(align, prefix.pack, true, build);
            }
            let offset = bytes.filter(|_| prefix.offset != 0).map(|_| {
                let head = build.int(prefix.offset.into());
                round_layout(head, align, build)
            });
            if prefix.align > 1 {
                align = alignment_bound(align, prefix.align, false, build);
            }
            if let Some(tail) = bytes {
                let total =
                    offset.map_or(tail, |head| build.binary(Binary::Add, Ty::I64, head, tail));
                bytes = Some(round_layout(total, align, build));
            }
        }
        bytes.unwrap_or(align)
    }
}

pub(super) fn alignment_bound(
    align: Operand,
    limit: u32,
    maximum: bool,
    build: &mut Builder,
) -> Operand {
    let limit = build.int(u128::from(limit));
    let (a, b) = if maximum {
        (limit, align)
    } else {
        (align, limit)
    };
    let replace = build.cmp(Cmp::ULt, Ty::I64, a, b);
    let flag = build.convert(Convert::ZExt, Ty::I64, Ty::I64, replace);
    let zero = build.int(0);
    let mask = build.binary(Binary::Sub, Ty::I64, zero, flag);
    let different = build.binary(Binary::Xor, Ty::I64, align, limit);
    let bits = build.binary(Binary::And, Ty::I64, different, mask);
    build.binary(Binary::Xor, Ty::I64, align, bits)
}

pub(super) fn round_layout(bytes: Operand, align: Operand, build: &mut Builder) -> Operand {
    let one = build.int(1);
    let round = build.binary(Binary::Sub, Ty::I64, align, one);
    let padded = build.binary(Binary::Add, Ty::I64, bytes, round);
    let mask = build.unary(Unary::BitNot, Ty::I64, round);
    build.binary(Binary::And, Ty::I64, padded, mask)
}
