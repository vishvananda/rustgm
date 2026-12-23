use super::model::{ObjectAbi, ObjectClasses};
use super::{
    Abi, Address, Builder, FloatType, HashSet, Layouts, Lower, Memory, NEVER, Operand, Primitive,
    Shape, SignatureId, Slot, Ty, TypeId, Types, ValueId, array_length,
};
use crate::names::types::aggregates::Aggregates;
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;
use crate::source::output_index;

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Eightbyte {
    #[default]
    Empty,
    SseUp,
    Sse,
    Integer,
}

struct Classification<'a> {
    types: &'a Types,
    layouts: &'a Layouts,
    aggregates: &'a Aggregates,
    classes: [Eightbyte; 2],
    overlapping: bool,
    visited: &'a mut HashSet<(TypeId, u8)>,
}

#[derive(Clone, Copy)]
pub(super) enum AggregateAbi {
    Ordinary,
    Object(ObjectAbi),
    Scalar(Ty),
}

// The cached classification may store its own tag outside ObjectAbi.
#[cfg(test)]
const _: () = assert!(std::mem::size_of::<AggregateAbi>() <= 24);

impl AggregateAbi {
    pub(super) fn scalar(self) -> Option<Ty> {
        match self {
            Self::Scalar(ty) => Some(ty),
            _ => None,
        }
    }
}

impl Lower<'_> {
    // An owned closure body uses a tuple to describe its fields. Its
    // callers pass a closure, whose environment is always addressed.
    // Keep the ordinary tuple signature available to unrelated functions.
    pub(super) fn capture_signature(
        &mut self,
        source: TypeId,
        id: SignatureId,
        receiver: u32,
    ) -> LowerResult<SignatureId> {
        let Shape::Function { parameters, .. } = self.source.types.get(source) else {
            unreachable!()
        };
        let capture = self.source.types.lists.get(parameters)[0];
        // An indirectly passed environment can be a borrowed closure
        // receiver, so it does not inherit the facts of an owned argument.
        if self.object_layout(capture).is_none() || self.declared_tag(capture).is_some() {
            return Ok(id);
        }
        let abi = &self.program.signatures[id.index()];
        self.parameter_types
            .extend_from_slice(self.program.params(abi));
        self.parameter_types[receiver as usize] = Ty::Ptr;
        let adjusted =
            self.program
                .signature(self.parameter_types.drain(..), abi.result, abi.never)?;
        self.program
            .copy_signature_facts(id, adjusted, Some(receiver), None);
        Ok(adjusted)
    }

    fn c_abi_type(&self, ty: TypeId) -> Ty {
        self.declared_tag(ty).unwrap_or_else(|| self.ty(ty).0)
    }

    pub(super) fn c_aggregate(&mut self, ty: TypeId) -> AggregateAbi {
        let types = &self.source.types;
        let aggregates = &self.source.aggregates;
        // The C convention applies to every object passed by value.
        // A tuple or a wide pointer cannot use a Rust indirect parameter
        // just because its type is not a nominal record.
        if self.object_layout(ty).is_none() {
            return AggregateAbi::Ordinary;
        }
        let mut carrier = ty;
        let abi = loop {
            if let Some(&abi) = self.c_aggregates.get(&carrier) {
                break abi;
            }
            let abi = if let Some(tag) = self.declared_tag(carrier) {
                AggregateAbi::Scalar(tag)
            } else if let Shape::Aggregate(_, nominal, ..) = types.get(carrier)
                && aggregates.nominals[nominal as usize].repr.transparent
            {
                self.c_transparent_path.push(carrier);
                let field = aggregates.variants(nominal)[0]
                    .fields
                    .clone()
                    .map(|field| aggregates.field_type(carrier, field))
                    .find(|&ty| {
                        self.layouts
                            .object_concrete(types, ty)
                            .is_some_and(|layout| layout.size != 0)
                    });
                let Some(field) = field else {
                    break AggregateAbi::Ordinary;
                };
                carrier = field;
                continue;
            } else if self.object_layout(carrier).is_some() {
                self.classify_object(carrier)
            } else if self.ty(carrier).0 != Ty::Void {
                break AggregateAbi::Scalar(self.ty(carrier).0);
            } else {
                break AggregateAbi::Ordinary;
            };
            self.c_aggregates.insert(carrier, abi);
            break abi;
        };
        self.c_aggregates
            .extend(self.c_transparent_path.drain(..).map(|ty| (ty, abi)));
        abi
    }

    fn classify_object(&mut self, ty: TypeId) -> AggregateAbi {
        let Some(layout) = self.object_layout(ty) else {
            return AggregateAbi::Ordinary;
        };
        let classes = if layout.size > 16 {
            None
        } else {
            use Eightbyte::{Empty, Integer, Sse, SseUp};

            let mut classification = Classification {
                types: &self.source.types,
                layouts: self.layouts,
                aggregates: &self.source.aggregates,
                classes: [Eightbyte::Empty; 2],
                overlapping: false,
                visited: &mut self.c_abi_visited,
            };
            if !classification.walk(ty, 0) {
                classification.visited.clear();
                return AggregateAbi::Object(ObjectAbi {
                    bytes: layout.size,
                    align: layout.align(),
                    classes: Some(ObjectClasses::Memory),
                });
            }
            classification.visited.clear();
            let mut classes = classification.classes;

            if classes == [Sse, SseUp] {
                if layout.vector_128() {
                    return AggregateAbi::Object(ObjectAbi {
                        bytes: layout.size,
                        align: layout.align(),
                        classes: Some(ObjectClasses::SseSseUp),
                    });
                }
                return AggregateAbi::Scalar(Ty::F128);
            }
            // An upper SSE eightbyte without a preceding SSE class gets its own register.
            if classes[1] == SseUp {
                classes[1] = Sse;
            }
            Some(match (classes[0], classes[1], layout.size <= 8) {
                (Integer, _, true) => ObjectClasses::Integer,
                (Sse, _, true) => ObjectClasses::Sse,
                (Empty, _, true) => ObjectClasses::None,
                (Integer, Integer, false) => ObjectClasses::IntegerInteger,
                (Integer, Sse, false) => ObjectClasses::IntegerSse,
                (Integer, Empty, false) => ObjectClasses::IntegerNone,
                (Sse, Integer, false) => ObjectClasses::SseInteger,
                (Sse, Sse, false) => ObjectClasses::SseSse,
                (Sse, Empty, false) => ObjectClasses::SseNone,
                (Empty, Integer, false) => ObjectClasses::NoneInteger,
                (Empty, Sse, false) => ObjectClasses::NoneSse,
                (Empty, Empty, false) => ObjectClasses::NoneNone,
                (SseUp, _, _) | (_, SseUp, false) => unreachable!(),
            })
        };
        AggregateAbi::Object(ObjectAbi {
            bytes: layout.size,
            align: layout.align(),
            classes,
        })
    }

    pub(super) fn c_signature(
        &mut self,
        parameters: &[TypeId],
        result: TypeId,
    ) -> LowerResult<SignatureId> {
        let result_abi = self.c_aggregate(result);
        let direct_result = match result_abi {
            AggregateAbi::Object(object) => Some(object),
            _ => None,
        };
        let scalar_result = result_abi.scalar();
        let hidden_result = direct_result.is_none()
            && scalar_result.is_none()
            && self.object_layout(result).is_some()
            && self.declared_tag(result).is_none();
        let mut params = std::mem::take(&mut self.parameter_types);
        if hidden_result {
            params.push(Ty::Ptr);
        }
        let start = self.program.parameters.len();
        let mut foreign_wide = false;
        for &param in parameters {
            let abi = self.c_aggregate(param);
            if let AggregateAbi::Object(object) = abi {
                self.program
                    .object_params
                    .insert(output_index(start + params.len())?, object);
                params.push(Ty::Object);
            } else {
                let ty = abi.scalar().unwrap_or_else(|| self.c_abi_type(param));
                if ty != Ty::Void {
                    foreign_wide |= ty.wide_float();
                    params.push(ty.foreign_scalar());
                }
            }
        }
        let result_ty = if direct_result.is_some() {
            Ty::Object
        } else if hidden_result {
            Ty::Void
        } else {
            scalar_result.unwrap_or_else(|| self.c_abi_type(result))
        };
        let id = self.program.signature(
            params.drain(..),
            result_ty.foreign_scalar(),
            result == NEVER,
        )?;
        self.program.signatures[id.index()].foreign_wide_float =
            foreign_wide || result_ty.wide_float();
        self.parameter_types = params;
        if let Some(object) = direct_result {
            self.program.object_results.insert(id, object);
        }
        Ok(id)
    }
}

impl Lower<'_> {
    pub(super) fn expanded_rust_call_parameter(&self, signature: TypeId) -> Option<usize> {
        let Shape::Function {
            abi: Abi::RustCall,
            parameters,
            ..
        } = self.source.types.get(signature)
        else {
            return None;
        };
        Some(self.source.types.lists.get(parameters).len() - 1)
    }

    pub(super) fn store_rust_call_tuple(
        &self,
        build: &mut Builder,
        slot: Slot,
        ty: TypeId,
        mut parameter: u32,
    ) -> LowerResult<()> {
        let Shape::Tuple(fields) = self.source.types.get(ty) else {
            unreachable!()
        };
        let base = Address::slot(slot, self.slot_alignment(ty));
        for (index, &field) in self.source.types.lists.get(fields).iter().enumerate() {
            let abi = self.abi_type(field);
            if abi == Ty::Void {
                continue;
            }
            let address = base.offset(build, self.layouts.tuple_offset(ty, output_index(index)?));
            let input = Operand::parameter(parameter);
            if self.indirect(field) {
                let layout = self
                    .object_layout(field)
                    .ok_or(Missing("aggregate layout"))?;
                build.copy_object(
                    layout.size,
                    address.align,
                    Memory::Pointer(input),
                    address.memory,
                );
            } else {
                self.abi_store_memory(build, field, abi, input, address.memory, address.align);
            }
            parameter += 1;
        }
        Ok(())
    }

    pub(super) fn push_rust_call_tuple(
        &mut self,
        body: &super::Body,
        build: &mut Builder,
        input: ValueId,
        ty: TypeId,
    ) -> LowerResult<()> {
        let Some(&slot) = self.objects.get(&input) else {
            return Ok(());
        };
        let Shape::Tuple(fields) = self.source.types.get(ty) else {
            unreachable!()
        };
        let slot = if self
            .source
            .types
            .lists
            .get(fields)
            .iter()
            .any(|&ty| self.indirect(ty))
        {
            self.owned_argument(body, input, slot, build)
        } else {
            slot
        };
        let base = Address::slot(slot, self.slot_alignment(ty));
        for (index, &field) in self.source.types.lists.get(fields).iter().enumerate() {
            let abi = self.abi_type(field);
            if abi == Ty::Void {
                continue;
            }
            let address = base.offset(build, self.layouts.tuple_offset(ty, output_index(index)?));
            let argument = if self.indirect(field) {
                build.memory_address(address.memory)
            } else {
                self.abi_load_memory(build, field, abi, address.memory, address.align)
            };
            self.call_args.push(argument);
        }
        Ok(())
    }
}

impl Classification<'_> {
    fn walk(&mut self, ty: TypeId, offset: u64) -> bool {
        let types = self.types;
        let ty = types.revealed(ty).unwrap_or(ty);
        let Some(layout) = self.layouts.object_concrete(types, ty) else {
            return false;
        };
        if layout.size == 0 {
            return true;
        }
        match types.get(ty) {
            Shape::Aggregate(_, nominal, ..) if !layout.vector_128() => {
                let aggregates = self.aggregates;
                let nominal_decl = &aggregates.nominals[nominal as usize];
                self.overlapping |= nominal_decl.is_union || nominal_decl.is_enum;
                // Merging the same bytes from another alternative is idempotent.
                // Keep the offset because it determines alignment and register class.
                if self.overlapping {
                    let Ok(byte) = u8::try_from(offset) else {
                        return false;
                    };
                    if !self.visited.insert((ty, byte)) {
                        return true;
                    }
                }
                if let Some(tag) = layout.tag {
                    let bytes = u64::from(tag.width() / 8);
                    if !Self::classify_member(
                        offset,
                        bytes,
                        bytes,
                        Eightbyte::Integer,
                        &mut self.classes,
                    ) {
                        return false;
                    }
                }
                aggregates.variants(nominal).iter().all(|variant| {
                    variant.fields.clone().all(|field| {
                        let inner_offset = offset + self.layouts.field_offset(ty, field);
                        self.walk(aggregates.field_type(ty, field), inner_offset)
                    })
                })
            }
            Shape::Closure(_, _, _, environment) => self.walk(environment, offset),
            Shape::Tuple(fields) => {
                types
                    .lists
                    .get(fields)
                    .iter()
                    .enumerate()
                    .all(|(index, &field)| {
                        let Ok(field_index) = u32::try_from(index) else {
                            return false;
                        };
                        self.walk(field, offset + self.layouts.tuple_offset(ty, field_index))
                    })
            }
            Shape::Array(element, length) => {
                let Some(element_layout) = self.layouts.object_concrete(types, element) else {
                    return false;
                };
                let stride = element_layout.size;
                stride == 0
                    || (0..array_length(length))
                        .all(|index| self.walk(element, offset + index * stride))
            }
            _ => {
                if layout.vector_128()
                    || matches!(
                        types.get(ty),
                        Shape::Primitive(Primitive::Float(FloatType::F128))
                    )
                {
                    if !offset.is_multiple_of(u64::from(layout.align())) {
                        return false;
                    }
                    self.classes[0] = self.classes[0].max(Eightbyte::Sse);
                    self.classes[1] = self.classes[1].max(Eightbyte::SseUp);
                    return true;
                }
                let class = if matches!(
                    types.get(ty),
                    Shape::Primitive(Primitive::Float(
                        FloatType::F16 | FloatType::F32 | FloatType::F64,
                    ))
                ) {
                    Eightbyte::Sse
                } else {
                    Eightbyte::Integer
                };
                Self::classify_member(
                    offset,
                    layout.size,
                    u64::from(layout.align()),
                    class,
                    &mut self.classes,
                )
            }
        }
    }

    fn classify_member(
        offset: u64,
        size: u64,
        align: u64,
        class: Eightbyte,
        classes: &mut [Eightbyte; 2],
    ) -> bool {
        if !offset.is_multiple_of(align) {
            return false;
        }
        for byte in offset / 8..=(offset + size - 1) / 8 {
            let Ok(index) = usize::try_from(byte) else {
                return false;
            };
            let Some(current) = classes.get_mut(index) else {
                return false;
            };
            *current = (*current).max(class);
        }
        true
    }
}
