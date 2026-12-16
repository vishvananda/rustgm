use super::super::layout::DynamicTail;
use super::{Evaluation, Missing, Result, Shape, Site, TypeId, Value, pop_value};
use crate::names::types::declarations::generics::Argument;

impl Evaluation<'_, '_> {
    pub(super) fn const_value_layout(
        &mut self,
        item: TypeId,
        size: bool,
        source: Site,
    ) -> Result<Value> {
        let typed = &self.checker.typed;
        let Shape::Item(_, _, arguments, _) = typed.types.get(item) else {
            unreachable!()
        };
        let [Argument::Type(target)] = typed.types.arguments.get(arguments) else {
            unreachable!()
        };
        let ty = target.resolved_type()?;
        let pointer = pop_value(&mut self.values)?;
        if typed.types.sized(ty) {
            let layout = self.transfer_layout(ty)?;
            let value = if size {
                layout.size
            } else {
                u64::from(layout.align())
            };
            return Ok(Value::scalar(value.into()));
        }
        let work = self.memory_layout.get_or_insert_with(Box::default);
        work.prepare_roots(typed, self.checker.graph, std::iter::once(ty))?;
        let tail = work
            .layouts
            .prepare_dynamic_layout(typed, ty)
            .ok_or_else(|| {
                self.checker
                    .error(source, "unsupported constant dynamically sized layout")
            })?
            .tail;
        let (tail_size, tail_align) = self.const_layout_tail(pointer, ty, tail, size, source)?;
        let plan = self
            .memory_layout
            .as_ref()
            .ok_or(Missing("constant memory layout"))?
            .layouts
            .dynamic_layout(ty)
            .ok_or(Missing("memory layout entry"))?;
        let (bytes, align) = plan.extend(tail_size, tail_align).ok_or_else(|| {
            self.checker.error(
                source,
                "dynamic layout exceeds the target object-size limit",
            )
        })?;
        Ok(Value::scalar(if size {
            bytes.into()
        } else {
            align.into()
        }))
    }

    fn const_layout_tail(
        &mut self,
        pointer: Value,
        ty: TypeId,
        tail: DynamicTail,
        size: bool,
        source: Site,
    ) -> Result<(u64, u32)> {
        let typed = &self.checker.typed;
        let metadata = match pointer {
            Value::Pointer(id) => Some(self.products.pointer(id).metadata),
            _ => None,
        };
        match tail {
            DynamicTail::Sequence(element) => {
                let bytes = if size && element.size != 0 {
                    let length = if let Some(length) = metadata {
                        length
                    } else {
                        let place = self.dereference_place(source, pointer)?;
                        match place
                            .ty
                            .and_then(|ty| typed.aggregates.tail_array_length(&typed.types, ty))
                        {
                            Some(length) => length,
                            None => self.constant_length(place, source)?,
                        }
                    };
                    length.checked_mul(element.size).ok_or_else(|| {
                        self.checker.error(
                            source,
                            "dynamic layout exceeds the target object-size limit",
                        )
                    })?
                } else {
                    0
                };
                Ok((bytes, element.align()))
            }
            DynamicTail::Object => {
                let concrete = if let Some(index) = metadata {
                    typed
                        .types
                        .shapes
                        .get(index as usize)
                        .map(|_| TypeId::new(index as usize))
                } else {
                    let place = self.dereference_place(source, pointer)?;
                    place.ty.and_then(|from| {
                        typed
                            .aggregates
                            .object_storage_source(&typed.types, from, ty)
                    })
                }
                .filter(|&concrete| typed.types.sized(concrete))
                .ok_or_else(|| {
                    self.checker.error(
                        source,
                        "constant object layout requires valid vtable metadata",
                    )
                })?;
                let layout = self.transfer_layout(concrete)?;
                Ok((if size { layout.size } else { 0 }, layout.align()))
            }
        }
    }
}
