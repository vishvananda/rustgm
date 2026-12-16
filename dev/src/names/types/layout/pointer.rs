use super::super::declarations::generics::Argument;
use super::super::store::UNIT;
use super::{Graph, IntType, Primitive, Shape, TypeId, TypedCrate, Types};
use crate::names::source_bindings::{Role, SourceIntrinsic};

#[derive(Clone, Copy)]
pub(in crate::names::types) enum MetadataWord {
    Thin,
    Length,
    Table(TypeId),
}

impl TypedCrate {
    pub(in crate::names::types) fn pointee_metadata_word(
        &self,
        pointee: TypeId,
    ) -> Option<MetadataWord> {
        if self.types.thin_pointee(pointee) {
            return Some(MetadataWord::Thin);
        }
        let tail = self.aggregates.terminal_storage(&self.types, pointee)?;
        match self.types.get(tail) {
            Shape::Slice(_) | Shape::Primitive(Primitive::Str) => Some(MetadataWord::Length),
            Shape::Object(..) => Some(MetadataWord::Table(tail)),
            _ => None,
        }
    }

    pub(in crate::names::types) fn pointer_metadata_word(
        &self,
        graph: &Graph,
        pointer: TypeId,
        metadata: TypeId,
    ) -> std::result::Result<MetadataWord, &'static str> {
        let types = &self.types;
        let Shape::Pointer(_, target_type) = types.get(pointer) else {
            return Err("expected a raw pointer type");
        };
        let kind = self
            .pointee_metadata_word(target_type)
            .ok_or("unsupported raw pointer metadata")?;
        let valid = match kind {
            MetadataWord::Thin => metadata == UNIT,
            MetadataWord::Length => metadata == Primitive::Integer(IntType::Usize).ty(),
            MetadataWord::Table(tail) => {
                matches!(types.get(metadata), Shape::Aggregate(owner, _, _, args)
                if graph.role(Role::DynMetadata) == Some(owner)
                && matches!(types.arguments.get(args), [Argument::Type(argument)] if argument.concrete().is_some_and(|object|
                    object == tail || self.type_digest(graph, tail).is_some_and(|digest| self.type_digest(graph, object) == Some(digest)))))
            }
        };
        if valid {
            Ok(kind)
        } else {
            Err("metadata type does not match the raw pointer pointee")
        }
    }

    pub(in crate::names::types) fn raw_pointer_parts(
        &self,
        graph: &Graph,
        data: TypeId,
        output: TypeId,
        metadata: TypeId,
    ) -> std::result::Result<MetadataWord, &'static str> {
        if !matches!(self.types.get(data), Shape::Pointer(_, target) if self.types.thin_pointee(target))
        {
            return Err("raw pointer construction requires thin raw data");
        }
        self.pointer_metadata_word(graph, output, metadata)
    }
}

pub(in crate::names::types) struct PointerIntrinsic {
    pub(in crate::names::types) pointee: TypeId,
    pub(in crate::names::types) unsigned: bool,
}

pub(in crate::names::types) fn intrinsic(
    types: &Types,
    item: TypeId,
    operation: SourceIntrinsic,
) -> std::result::Result<PointerIntrinsic, &'static str> {
    let Shape::Item(_, signature, arguments, _) = types.get(item) else {
        unreachable!()
    };
    let Shape::Function {
        parameters, result, ..
    } = types.get(signature)
    else {
        unreachable!()
    };
    let &[input, delta] = types.lists.get(parameters) else {
        unreachable!()
    };
    let unsigned = operation == SourceIntrinsic::PtrOffsetFromUnsigned
        || delta == Primitive::Integer(IntType::Usize).ty();
    if operation == SourceIntrinsic::SliceGetUnchecked {
        let parts = |ty| match types.get(ty) {
            Shape::Pointer(mutable, pointee) => Some((mutable, false, pointee)),
            Shape::Reference(mutable, _, pointee) => Some((mutable, true, pointee)),
            _ => None,
        };
        // The declaration's ChangePointee bound relates the reference
        // lifetimes. Native storage only needs their kind and pointee.
        if let Some((mutable, reference, slice)) = parts(input)
            && let Some((output_mutable, output_reference, pointee)) = parts(result)
            && (mutable, reference) == (output_mutable, output_reference)
            && matches!(types.get(slice), Shape::Slice(element) if element == pointee)
            && matches!(types.arguments.get(arguments), [_, _, Argument::Type(element)] if element.concrete() == Some(pointee))
        {
            return Ok(PointerIntrinsic { pointee, unsigned });
        }
        return Err("slice projection requires matching slice and element pointers");
    }
    if let Shape::Pointer(_, pointee) = types.get(input)
        && (types.sized(pointee)
            || operation == SourceIntrinsic::PtrGuaranteedCmp && types.thin_pointee(pointee))
        && if operation.pointer_difference() || operation == SourceIntrinsic::PtrGuaranteedCmp {
            input == delta
        } else {
            matches!(
                types.get(delta),
                Shape::Primitive(Primitive::Integer(IntType::Isize | IntType::Usize))
            )
        }
    {
        return Ok(PointerIntrinsic { pointee, unsigned });
    }
    Err("pointer intrinsic requires a thin raw pointer and pointer-sized integer")
}
