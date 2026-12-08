//! Validate every nested representation, including fields of objects passed in memory.
use super::{Class, Field, Kind, Node, Query, TypeId};
use crate::support::hash::HashSet;
use crate::{
    abi::layout::{Layout, Shape},
    types::{Kind as Type, Primitive, aggregate::Representation},
};
enum Work {
    Enter(TypeId),
    Finish(TypeId, Node),
}
impl Query<'_> {
    pub(super) fn validate(&mut self, root: TypeId) -> Result<(), &'static str> {
        let mut work = vec![Work::Enter(root)];
        let mut active = HashSet::default();
        while let Some(next) = work.pop() {
            self.charge(1)?;
            match next {
                Work::Enter(ty) => {
                    if self.cache.nodes.contains_key(&ty) {
                        continue;
                    }
                    if !active.insert(ty) {
                        return Err("cycle in C aggregate field graph");
                    }
                    let node = self.node(ty)?;
                    self.retain(size_of::<Node>() + size_of::<TypeId>() + 48)?;
                    let children = match &node.kind {
                        Kind::Scalar(_) | Kind::Vector => Vec::new(),
                        Kind::Array { element, .. } => vec![*element],
                        Kind::Fields(fields) => fields.iter().map(|field| field.ty).collect(),
                    };
                    work.push(Work::Finish(ty, node));
                    work.extend(children.into_iter().rev().map(Work::Enter));
                }
                Work::Finish(ty, mut node) => {
                    if node.bytes > 16 {
                        node.contains_wide_vector = match &node.kind {
                            Kind::Vector => true,
                            Kind::Scalar(_) => false,
                            Kind::Array {
                                element, length, ..
                            } => *length != 0 && self.contains_wide_vector(*element),
                            Kind::Fields(fields) => {
                                self.charge(fields.len())?;
                                fields
                                    .iter()
                                    .any(|field| self.contains_wide_vector(field.ty))
                            }
                        };
                    }
                    active.remove(&ty);
                    self.cache.nodes.insert(ty, node);
                }
            }
        }
        Ok(())
    }
    fn node(&mut self, ty: TypeId) -> Result<Node, &'static str> {
        let layout = *self
            .layouts
            .get(ty)
            .ok_or("missing C aggregate field layout")?;
        if !layout.align.is_power_of_two() {
            return Err("invalid C aggregate alignment");
        }
        let kind = self
            .types
            .kind(ty)
            .ok_or("missing C aggregate field type")?;
        let kind = if kind == Type::Primitive(Primitive::F128) {
            // The quad payload occupies one XMM register as SSE and SSEUP.
            Kind::Vector
        } else if super::super::scalar(kind)
            && matches!(layout.shape, Shape::Scalar)
            && layout.size != 0
        {
            Kind::Scalar(super::super::scalar_class(kind))
        } else if let Some(carrier) = self.carrier(ty, layout)? {
            carrier
        } else if matches!(kind, Type::Array { .. } | Type::ArrayTerm { .. }) {
            self.array(layout)?
        } else if let Type::Adt(item, _) = kind {
            let definition = self
                .definitions
                .get(item)
                .ok_or("missing nested C aggregate declaration")?;
            if definition.repr.representation == Representation::Simd {
                let crate::types::aggregate::SimdShape::Ready { lane, count } =
                    self.definitions.simd_shape(self.types, ty)?
                else {
                    return Err("C SIMD boundary requires completed vector fields");
                };
                match (layout.size, layout.align) {
                    (16, 16) => {}
                    (32, 32) | (64, 64) => {
                        let lane = self.layouts.get(lane).ok_or("missing C SIMD lane layout")?;
                        if lane.size.checked_mul(count) != Some(layout.size) {
                            return Err("C wide SIMD boundary requires full-width vector lanes");
                        }
                    }
                    _ => {
                        return Err(
                            "C SIMD boundary requires a naturally aligned 128-, 256- or 512-bit vector",
                        );
                    }
                }
                Kind::Vector
            } else {
                if !matches!(
                    definition.kind,
                    crate::types::aggregate::Kind::Struct
                        | crate::types::aggregate::Kind::Union
                        | crate::types::aggregate::Kind::Enum
                ) || !matches!(
                    definition.repr.representation,
                    Representation::C | Representation::Transparent | Representation::Rust
                ) || layout.size == 0
                {
                    return Err("C aggregate ABI profile requires nonempty aligned repr(C) fields");
                }
                // Use actual offsets, not declaration order. A transparent
                // payload is at zero and Rust-layout fields may be reordered.
                self.fields(layout)?
            }
        } else {
            return Err("C aggregate ABI profile requires scalar, array or repr(C) fields");
        };
        Ok(Node {
            bytes: layout.size,
            align: layout.align,
            kind,
            contains_wide_vector: false,
        })
    }
    fn contains_wide_vector(&self, ty: TypeId) -> bool {
        self.cache
            .nodes
            .get(&ty)
            .is_some_and(|child| child.contains_wide_vector)
    }
    fn carrier(&mut self, ty: TypeId, layout: Layout) -> Result<Option<Kind>, &'static str> {
        if self
            .layouts
            .fieldless_enum_scalar(self.types, self.definitions, ty)?
            .is_some()
        {
            return Ok(Some(Kind::Scalar(Class::Integer)));
        }
        if let Some(niche) = self.layouts.niche(&layout)? {
            if niche.owner != ty {
                return Err("nullable C field belongs to another type");
            }
            return Ok(Some(Kind::Scalar(Class::Integer)));
        }
        let Some(Type::Adt(item, _)) = self.types.kind(ty) else {
            return Ok(None);
        };
        if self
            .definitions
            .get(item)
            .is_some_and(|definition| definition.repr.representation == Representation::Transparent)
            && let Some(leaf) = self
                .layouts
                .transparent_scalar(self.types, self.definitions, ty)?
        {
            let kind = self
                .types
                .kind(leaf)
                .ok_or("missing nested C scalar payload")?;
            if kind == Type::Primitive(Primitive::F128) {
                return Ok(Some(Kind::Vector));
            }
            if super::super::scalar(kind) {
                return Ok(Some(Kind::Scalar(super::super::scalar_class(kind))));
            }
        }
        Ok(None)
    }
    fn array(&mut self, layout: Layout) -> Result<Kind, &'static str> {
        let Shape::Array {
            element,
            stride,
            length,
        } = layout.shape
        else {
            return Err("C array field has no checked array layout");
        };
        let element = self.types.storage_head(element)?;
        let child = *self
            .layouts
            .get(element)
            .ok_or("missing C array element layout")?;
        if stride != child.size
            || layout.align != child.align
            || stride.checked_mul(length) != Some(layout.size)
        {
            return Err("C array field span differs from element layout");
        }
        if length != 0 {
            self.field(layout, element, 0)?;
        }
        Ok(Kind::Array {
            element,
            stride,
            length,
        })
    }
    fn fields(&mut self, layout: Layout) -> Result<Kind, &'static str> {
        let Shape::Aggregate { tag, .. } = layout.shape else {
            return Err("C aggregate field has invalid layout");
        };
        let mut children = Vec::new();
        if let Some(tag) = tag {
            let ty = TypeId::primitive(tag.ty);
            self.layouts
                .demand(self.types, self.definitions, ty)
                .map_err(|error| error.message)?;
            self.field(layout, ty, tag.offset)?;
            self.retain(size_of::<Field>())?;
            children.push(Field {
                ty,
                offset: tag.offset,
            });
        } else if self.layouts.variants(&layout).len() != 1 {
            return Err("C struct field has invalid variant layout");
        }
        // Each variant contributes its fields at the checked physical offsets.
        // The classifier merges their overlapping eightbytes like other unions.
        for variant in self.layouts.variants(&layout) {
            let fields = self
                .types
                .list(variant.fields)
                .ok_or("missing C aggregate field types")?;
            let offsets = self.layouts.offsets(variant);
            if fields.len() != offsets.len() {
                return Err("C aggregate field offsets differ from types");
            }
            super::super::storage(
                self.retained,
                fields
                    .len()
                    .checked_mul(size_of::<Field>())
                    .ok_or("C field storage overflow")?,
            )?;
            super::super::account_work(self.steps, fields.len().saturating_add(1))?;
            children.reserve(fields.len());
            for (&ty, &offset) in fields.iter().zip(offsets) {
                let ty = self.types.storage_head(ty)?;
                if self.field(layout, ty, offset)?.size != 0 {
                    children.push(Field { ty, offset });
                }
            }
        }
        Ok(Kind::Fields(children.into_boxed_slice()))
    }
    fn field(&self, parent: Layout, ty: TypeId, offset: u64) -> Result<Layout, &'static str> {
        let child = self
            .layouts
            .get(ty)
            .ok_or("missing nested C field layout")?;
        if offset
            .checked_add(child.size)
            .is_none_or(|end| end > parent.size)
        {
            return Err("C aggregate ABI field exceeds object span");
        }
        Ok(*child)
    }
}
