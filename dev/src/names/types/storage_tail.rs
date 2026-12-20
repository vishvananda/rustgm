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

    /// A reborrow may shorten a trait object's lifetime through the
    /// unsized tail of a struct, even through invariant storage. All
    /// other arguments must stay unchanged at every level.
    pub(super) fn reborrowed_object_tail(
        &self,
        types: &Types,
        mut from: TypeId,
        mut to: TypeId,
    ) -> Option<(TypeId, TypeId)> {
        use super::declarations::generics::Argument;
        if types.sized(from) || types.sized(to) {
            return None;
        }
        let old = self.terminal_storage(types, from)?;
        let new = self.terminal_storage(types, to)?;
        if !matches!((types.get(old),types.get(new)),
            (Shape::Object(_,a),Shape::Object(_,b)) if a==b)
        {
            return None;
        }
        let changed = (Argument::Type(old.into()), Argument::Type(new.into()));
        // Only parameters used solely in the final field can unsize.
        // Selection published these indices while checking the conversion.
        for _ in 0..128 {
            if (from, to) == (old, new) {
                return Some((old, new));
            }
            let (Shape::Aggregate(_, a, al, aa), Shape::Aggregate(_, b, bl, ba)) =
                (types.get(from), types.get(to))
            else {
                return None;
            };
            if a != b || al != bl {
                return None;
            }
            let preserved = self.unsizing_preserved_arguments.get(&a)?;
            let before = types.arguments.get(aa);
            let after = types.arguments.get(ba);
            if before.len() != after.len()
                || before
                    .iter()
                    .zip(after)
                    .enumerate()
                    .any(|(index, (&a, &b))| {
                        a != b
                            && ((a, b) != changed
                                || preserved.iter().any(|&slot| slot as usize == index))
                    })
            {
                return None;
            }
            let field = self.struct_tail(a)?;
            from = self.field_type(from, field);
            to = self.field_type(to, field);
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

impl Types {
    // A field declared under a nominal's lifetime parameters can name a
    // different lifetime from its checked constant backing. The element
    // still has the same definition, type and const arguments, or the
    // same reference permission and pointee.
    pub(super) fn same_transfer_type(&self, actual: TypeId, requested: TypeId) -> bool {
        if actual == requested {
            return true;
        }
        match (self.get(actual), self.get(requested)) {
            (Shape::Reference(am, _, at), Shape::Reference(bm, _, bt)) => am == bm && at == bt,
            (Shape::Aggregate(ad, _, _, aa), Shape::Aggregate(bd, _, _, ba)) => {
                ad == bd && aa == ba
            }
            _ => false,
        }
    }

    pub(super) fn same_constant_storage(&self, actual: TypeId, requested: TypeId) -> bool {
        if self.same_transfer_type(actual, requested) {
            return true;
        }
        if !self.has_regions(actual) || !self.has_regions(requested) {
            return false;
        }
        // A constant can borrow slices of borrowed data. Compare each
        // structural pair once, ignoring only the lifetimes and retaining
        // the permission at every reference, even below a slice.
        let mut seen = crate::fasthash::HashSet::default();
        let mut work = vec![(actual, requested)];
        while let Some((a, b)) = work.pop() {
            if self.same_transfer_type(a, b) || !seen.insert((a, b)) {
                continue;
            }
            match (self.get(a), self.get(b)) {
                (Shape::Tuple(x), Shape::Tuple(y)) => {
                    let (x, y) = (self.lists.get(x), self.lists.get(y));
                    if x.len() != y.len() {
                        return false;
                    }
                    work.extend(x.iter().copied().zip(y.iter().copied()));
                }
                (Shape::Reference(mx, _, x), Shape::Reference(my, _, y)) if mx == my => {
                    work.push((x, y));
                }
                (Shape::Slice(x), Shape::Slice(y)) => work.push((x, y)),
                (Shape::Array(x, n), Shape::Array(y, m)) if n == m => work.push((x, y)),
                _ => return false,
            }
        }
        true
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
                self.types.same_constant_storage(actual, expected)
                    || self.types.is_byte(actual) && self.types.is_byte(expected)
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
