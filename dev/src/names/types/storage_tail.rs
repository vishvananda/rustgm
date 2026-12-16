use super::TypedCrate;
use super::aggregates::Aggregates;
use super::store::{List, Primitive, Shape, TypeId, Types, array_length};
use crate::names::types::store::length_words;

impl Aggregates {
    /// Follow completed struct and tuple storage to the field that owns the
    /// metadata. References and raw pointers end the storage traversal.
    pub(super) fn storage_tail(&self, types: &Types, ty: TypeId) -> Option<Shape<TypeId>> {
        self.terminal_storage(types, ty).map(|tail| types.get(tail))
    }

    pub(super) fn terminal_storage(&self, types: &Types, mut ty: TypeId) -> Option<TypeId> {
        for _ in 0..128 {
            match types.get(ty) {
                Shape::Aggregate(_, nominal, ..) => {
                    let Some(field) = self.struct_tail(nominal) else {
                        return Some(ty);
                    };
                    ty = self.field_type(ty, field);
                }
                Shape::Tuple(fields) => {
                    let Some(&tail) = types.lists.get(fields).last() else {
                        return Some(ty);
                    };
                    ty = tail;
                }
                _ => return Some(ty),
            }
        }
        None
    }

    pub(super) fn object_storage_source(
        &self,
        types: &Types,
        mut from: TypeId,
        mut to: TypeId,
    ) -> Option<TypeId> {
        for _ in 0..128 {
            match (types.get(from), types.get(to)) {
                (_, Shape::Object(..)) => return Some(types.revealed(from).unwrap_or(from)),
                (Shape::Aggregate(_, a, ..), Shape::Aggregate(_, b, ..)) if a == b => {
                    let tail = self.struct_tail(a)?;
                    from = self.field_type(from, tail);
                    to = self.field_type(to, tail);
                }
                (Shape::Tuple(a), Shape::Tuple(b)) => {
                    from = *types.lists.get(a).last()?;
                    to = *types.lists.get(b).last()?;
                }
                _ => return None,
            }
        }
        None
    }

    pub(super) fn tail_array_length(&self, types: &Types, ty: TypeId) -> Option<u64> {
        match self.storage_tail(types, ty)? {
            Shape::Array(_, length) => Some(array_length(length)),
            _ => None,
        }
    }
}

impl TypedCrate {
    pub(super) fn transparent_storage(&self, mut ty: TypeId) -> TypeId {
        for _ in 0..128 {
            ty = self.types.storage_base(ty);
            let Some((_, field_ty)) = self.transparent_field(ty) else {
                break;
            };
            if field_ty == ty {
                break;
            }
            ty = field_ty;
        }
        ty
    }

    pub(super) fn transparent_field(&self, ty: TypeId) -> Option<(u32, TypeId)> {
        let Shape::Aggregate(_, nominal, regions, arguments) = self.types.get(ty) else {
            return None;
        };
        let aggregates = &self.aggregates;
        let record = &aggregates.nominals[nominal as usize];
        if !record.repr.transparent || record.repr.align != 0 || record.repr.packed != 0 {
            return None;
        }
        let [variant] = aggregates.variants(nominal) else {
            return None;
        };
        if variant.fields.len() != 1 {
            return None;
        }
        let field = variant.fields.start;
        let field_ty = if ty == record.ty || arguments == List::EMPTY && regions == List::EMPTY {
            aggregates.field_type(ty, field)
        } else {
            aggregates.applied_field(ty, field).resolved()?
        };
        Some((field, field_ty))
    }

    pub(super) fn slice_storage_matches(&self, target: TypeId, allocation: TypeId) -> bool {
        let Shape::Slice(expected) = self.types.get(self.transparent_storage(target)) else {
            return false;
        };
        match self.types.get(allocation) {
            Shape::Array(actual, _) => {
                actual == expected || self.types.is_byte(actual) && self.types.is_byte(expected)
            }
            Shape::Primitive(Primitive::Str) => self.types.is_byte(expected),
            _ => false,
        }
    }

    pub(super) fn byte_slice_backing(
        &self,
        pointee: TypeId,
        bytes: usize,
    ) -> Option<Shape<TypeId>> {
        let Shape::Slice(element) = self.types.get(self.transparent_storage(pointee)) else {
            return None;
        };
        let bytes = bytes as u64;
        self.types
            .is_byte(element)
            .then_some(Shape::Array(element, length_words(bytes)))
    }
}
