use super::{Checker, IntType, List, Primitive, Shape, TypeId, Types, UNIT, instances, store};
use crate::names::external::MemoryOp;
use crate::source::Missing;

impl Checker<'_> {
    pub(super) fn reserve_memory_operations(
        &mut self,
        include: impl Fn(MemoryOp) -> bool,
    ) -> std::result::Result<(), Missing> {
        let Some(header) = self.graph.memory.as_deref() else {
            return Ok(());
        };
        for (def, element, operation) in header.declarations {
            if !include(operation) {
                continue;
            }
            self.reserve_library_parameters(def, &[element], header.source)?;
            self.typed
                .templates
                .insert(def, instances::Template::new(std::iter::once(element)));
            let element = self.typed.definition_type(element)?;
            let types = &mut self.typed.types;
            let signature = types.memory_signature(operation, element);
            let arguments = types.arguments.intern(&[element.into()]);
            self.typed.definitions[def.index()] =
                Some(types.intern(Shape::Item(def, signature, arguments, List::EMPTY)));
        }
        Ok(())
    }
}

impl Types {
    pub(in crate::names::types) fn memory_signature(
        &mut self,
        operation: MemoryOp,
        element: TypeId,
    ) -> TypeId {
        let mut pointer = |mutable| self.intern(Shape::Pointer(mutable, element));
        let byte = Primitive::Integer(IntType::U8).ty();
        let count = Primitive::Integer(IntType::Usize).ty();
        let (parameters, result): (&[_], _) = match operation {
            MemoryOp::Read | MemoryOp::ReadUnaligned | MemoryOp::ReadVolatile => {
                (&[pointer(false)], element)
            }
            MemoryOp::Write
            | MemoryOp::WriteUnaligned
            | MemoryOp::WriteVolatile
            | MemoryOp::WriteNontemporal => (&[pointer(true), element], UNIT),
            MemoryOp::Copy | MemoryOp::CopyNonoverlapping => {
                (&[pointer(false), pointer(true), count], UNIT)
            }
            MemoryOp::WriteBytes => (&[pointer(true), byte, count], UNIT),
            MemoryOp::SwapNonoverlapping => {
                let mut_ptr = pointer(true);
                (&[mut_ptr, mut_ptr], UNIT)
            }
        };
        let parameters = self.lists.intern(parameters);
        self.intern(Shape::Function {
            binders: 0,
            parameters,
            result,
            unsafe_: true,
            abi: store::Abi::Rust,
            variadic: false,
        })
    }
}
