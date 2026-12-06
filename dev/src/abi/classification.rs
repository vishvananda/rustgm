//! One cached x86-64 C boundary plan derives classes from prepared typed layouts.
mod composites;
#[cfg(test)]
#[path = "../../tests/invariants/indirect_arguments.rs"]
mod indirect_tests;
#[cfg(test)]
#[path = "../../tests/invariants/composite_classes.rs"]
mod tests;
use super::layout::{Layouts, Shape};
use crate::support::hash::HashMap;
use crate::types::{
    self, Kind, Store, TypeId,
    aggregate::{Definitions, Representation},
};
use std::sync::Arc;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Integer,
    Sse,
    None,
    SseUp,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Classes {
    Eightbytes { first: Class, second: Option<Class> },
    Sse256,
    Sse512,
    Memory,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Object {
    pub bytes: u64,
    pub align: u32,
    pub classes: Classes,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passing {
    Scalar(TypeId),
    Object(Object),
    Indirect(TypeId),
}
pub struct Plan {
    pub signature: TypeId,
    pub parameters: Box<[Passing]>,
    pub result: Passing,
}
#[derive(Default)]
pub struct Plans {
    signatures: HashMap<TypeId, Arc<Plan>>,
    types: HashMap<TypeId, Result<Passing, &'static str>>,
    composites: Option<Box<composites::Cache>>,
    pub steps: usize,
    pub retained_bytes: usize,
}
impl Plans {
    /// A scalar `LowIR` signature may still need source object marshalling.
    pub(crate) fn has_signature(&self, signature: TypeId) -> bool {
        self.signatures.contains_key(&signature)
    }
    fn charge(&mut self, work: usize) -> Result<(), &'static str> {
        account_work(&mut self.steps, work)
    }
    fn retain(&mut self, bytes: usize) -> Result<(), &'static str> {
        storage(&mut self.retained_bytes, bytes)
    }
    /// # Errors
    /// Rejects unsupported calling conventions, unresolved shapes and aggregate profiles.
    pub fn demand(
        &mut self,
        types: &Store,
        definitions: &Definitions,
        layouts: &mut Layouts,
        signature: TypeId,
    ) -> Result<Arc<Plan>, &'static str> {
        self.charge(1)?;
        if let Some(plan) = self.signatures.get(&signature) {
            return Ok(Arc::clone(plan));
        }
        let Some(Kind::Function {
            parameters,
            result,
            convention,
            ..
        }) = types.kind(signature)
        else {
            return Err("C ABI plan requires a function signature");
        };
        if !convention.abi.uses_c_calling_convention() {
            return Err("C ABI plan requires a C convention");
        }
        let parameters = types.list(parameters).ok_or("missing C ABI inputs")?;
        self.retain(
            parameters
                .len()
                .checked_mul(size_of::<Passing>())
                .and_then(|n| n.checked_add(96))
                .ok_or("C ABI plan storage overflow")?,
        )?;
        let mut passing = Vec::with_capacity(parameters.len());
        for &ty in parameters {
            passing.push(self.argument(types, definitions, layouts, ty)?);
        }
        let result = self.passing(types, definitions, layouts, result)?;
        let plan = Arc::new(Plan {
            signature,
            parameters: passing.into_boxed_slice(),
            result,
        });
        self.signatures.insert(signature, Arc::clone(&plan));
        Ok(plan)
    }
    /// Classify one actual argument using the same immutable type/layout cache.
    /// # Errors
    /// Rejects unsupported or unresolved C boundary types and exhausted budgets.
    pub fn passing(
        &mut self,
        types: &Store,
        definitions: &Definitions,
        layouts: &mut Layouts,
        ty: TypeId,
    ) -> Result<Passing, &'static str> {
        self.charge(1)?;
        if let Some(&passing) = self.types.get(&ty) {
            return passing;
        }
        self.retain(64)?;
        let value = self.classify(types, definitions, layouts, ty);
        self.types.insert(ty, value);
        value
    }
    /// Argument-only nominal policy is independent of the ordinary return cache.
    /// # Errors
    /// Rejects incomplete layouts, invalid transparent shapes and exhausted budgets.
    pub fn argument(
        &mut self,
        types: &Store,
        definitions: &Definitions,
        layouts: &mut Layouts,
        ty: TypeId,
    ) -> Result<Passing, &'static str> {
        if self
            .indirect_argument(types, definitions, layouts, ty)?
            .is_some()
        {
            return Ok(Passing::Indirect(ty));
        }
        self.passing(types, definitions, layouts, ty)
    }
    /// Read only the argument override, without classifying an ordinary C value.
    /// # Errors
    /// Rejects incomplete layouts, invalid transparent shapes and exhausted budgets.
    pub fn indirect_argument(
        &mut self,
        types: &Store,
        definitions: &Definitions,
        layouts: &mut Layouts,
        ty: TypeId,
    ) -> Result<Option<(u64, u32)>, &'static str> {
        if definitions.has_indirect_arguments() {
            self.charge(1)?;
            if self.composites.is_none() {
                self.retain(size_of::<composites::Cache>() + 16)?;
            }
            if self.composites.get_or_insert_default().indirect_argument(
                types,
                definitions,
                layouts,
                ty,
                &mut self.steps,
                &mut self.retained_bytes,
            )? {
                let layout = layouts
                    .get(types.storage_head(ty)?)
                    .ok_or("missing indirect argument layout")?;
                return Ok(Some((layout.size, layout.align)));
            }
        }
        Ok(None)
    }
    fn classify(
        &mut self,
        types: &Store,
        definitions: &Definitions,
        layouts: &mut Layouts,
        ty: TypeId,
    ) -> Result<Passing, &'static str> {
        let head = types.storage_head(ty)?;
        let id = layouts
            .demand(types, definitions, head)
            .map_err(|e| e.message)?;
        let layout = *layouts.at(id).ok_or("missing C ABI layout")?;
        let kind = types.kind(head).ok_or("missing C ABI type")?;
        if head == TypeId::UNIT
            || head == TypeId::NEVER
            || matches!(kind, Kind::FunctionItem { .. })
            || matches!(layout.shape, Shape::Scalar) && scalar(kind)?
        {
            return Ok(Passing::Scalar(ty));
        }
        if matches!(
            (kind, layout.shape),
            (Kind::Pointer { .. }, Shape::WidePointer)
        ) {
            // The data address and metadata occupy one SysV INTEGER eightbyte each.
            return Ok(Passing::Object(Object {
                bytes: layout.size,
                align: layout.align,
                classes: Classes::Eightbytes {
                    first: Class::Integer,
                    second: Some(Class::Integer),
                },
            }));
        }
        if let Some(tag) = layouts.fieldless_enum_scalar(types, definitions, head)? {
            return Ok(Passing::Scalar(tag));
        }
        let Kind::Adt(item, _) = kind else {
            return Err("C aggregate ABI profile requires a repr(C) scalar-field struct");
        };
        let definition = definitions
            .get(item)
            .ok_or("missing C aggregate declaration")?;
        if definition.repr.representation == Representation::Simd {
            if let Some(classes) = wide_vector_classes(types, definitions, layouts, head, layout)? {
                return Ok(Passing::Object(Object {
                    bytes: layout.size,
                    align: layout.align,
                    classes,
                }));
            }
            return self.composite(types, definitions, layouts, head, layout);
        }
        if let Some(passing) = nullable_scalar(layouts, &layout, head)? {
            return Ok(passing);
        }
        if definitions.owned_box() == Some(item)
            && let Some(leaf) = layouts.global_box_scalar(types, definitions, head, layout)?
        {
            return Ok(Passing::Scalar(leaf));
        }
        if definition.repr.representation == Representation::Transparent
            && let Some(leaf) = layouts.transparent_scalar(types, definitions, head)?
            && scalar(types.kind(leaf).ok_or("missing C scalar payload")?)?
        {
            return Ok(Passing::Scalar(leaf));
        }
        if !matches!(
            definition.kind,
            types::aggregate::Kind::Struct | types::aggregate::Kind::Union
        ) || definition.repr.representation != Representation::C
            || layout.size == 0
        {
            return Err("C aggregate ABI profile requires a nonempty aligned repr(C) struct");
        }
        if definition.kind == types::aggregate::Kind::Union || definition.repr.packed.is_some() {
            return self.composite(types, definitions, layouts, head, layout);
        }
        self.repr_c_struct(types, definitions, layouts, head, layout)
    }
    fn repr_c_struct(
        &mut self,
        types: &Store,
        definitions: &Definitions,
        layouts: &mut Layouts,
        head: TypeId,
        layout: super::layout::Layout,
    ) -> Result<Passing, &'static str> {
        let variant = *layouts
            .variants(&layout)
            .first()
            .ok_or("missing C aggregate field layout")?;
        let fields = types
            .list(variant.fields)
            .ok_or("missing C aggregate fields")?;
        let offsets = layouts.offsets(&variant);
        let mut classes = [Class::None; 2];
        for (index, &field) in fields.iter().enumerate() {
            self.charge(1)?;
            let field = types.storage_head(field)?;
            let kind = types.kind(field).ok_or("missing C field type")?;
            let child = layouts.get(field).ok_or("missing C field layout")?;
            if !scalar(kind)? || !matches!(child.shape, Shape::Scalar) || child.size == 0 {
                return self.composite(types, definitions, layouts, head, layout);
            }
            let offset = *offsets.get(index).ok_or("missing C field offset")?;
            if offset % u64::from(child.align) != 0 {
                return Err("C aggregate ABI field is not naturally aligned");
            }
            if layout.size <= 16 {
                let class = scalar_class(kind);
                let last = offset
                    .checked_add(child.size)
                    .and_then(|n| n.checked_sub(1))
                    .ok_or("C ABI field extent overflow")?;
                if last >= layout.size {
                    return Err("C ABI field exceeds object span");
                }
                for byte in offset / 8..=last / 8 {
                    let slot = classes
                        .get_mut(usize::try_from(byte).map_err(|_| "C ABI class index overflow")?)
                        .ok_or("C ABI field exceeds two eightbytes")?;
                    *slot = match (*slot, class) {
                        (Class::Integer, _) | (_, Class::Integer) => Class::Integer,
                        _ => class,
                    };
                }
            }
        }
        let classes = if layout.size > 16 {
            Classes::Memory
        } else {
            Classes::Eightbytes {
                first: classes[0],
                second: (layout.size > 8).then_some(classes[1]),
            }
        };
        Ok(Passing::Object(Object {
            bytes: layout.size,
            align: layout.align,
            classes,
        }))
    }
    fn composite(
        &mut self,
        types: &Store,
        definitions: &Definitions,
        layouts: &mut Layouts,
        head: TypeId,
        layout: super::layout::Layout,
    ) -> Result<Passing, &'static str> {
        if self.composites.is_none() {
            self.retain(size_of::<composites::Cache>() + 16)?;
        }
        let classes = self.composites.get_or_insert_default().demand(
            types,
            definitions,
            layouts,
            head,
            &mut self.steps,
            &mut self.retained_bytes,
        )?;
        Ok(Passing::Object(Object {
            bytes: layout.size,
            align: layout.align,
            classes,
        }))
    }
}
fn wide_vector_classes(
    types: &Store,
    definitions: &Definitions,
    layouts: &Layouts,
    head: TypeId,
    layout: super::layout::Layout,
) -> Result<Option<Classes>, &'static str> {
    let classes = match (layout.size, layout.align) {
        (32, 32) => Classes::Sse256,
        (64, 64) => Classes::Sse512,
        _ => return Ok(None),
    };
    let types::aggregate::SimdShape::Ready { lane, count } = definitions.simd_shape(types, head)?
    else {
        return Err("C SIMD boundary requires completed vector fields");
    };
    let lane = layouts.get(lane).ok_or("missing C SIMD lane layout")?;
    if lane.size.checked_mul(count) != Some(layout.size) {
        return Err("C wide SIMD boundary requires full-width vector lanes");
    }
    Ok(Some(classes))
}

fn scalar_class(kind: Kind) -> Class {
    if matches!(kind, Kind::Primitive(p) if p.is_float()) {
        Class::Sse
    } else {
        Class::Integer
    }
}

fn scalar(kind: Kind) -> Result<bool, &'static str> {
    if matches!(
        kind,
        Kind::Primitive(types::Primitive::F16 | types::Primitive::F128)
    ) {
        return Err("wide floating C ABI is not implemented");
    }
    Ok(
        matches!(kind,Kind::Primitive(p) if p!=types::Primitive::Str)
            || matches!(
                kind,
                Kind::Pattern { .. }
                    | Kind::Reference { .. }
                    | Kind::Pointer { .. }
                    | Kind::Function { .. }
            ),
    )
}

fn account_work(steps: &mut usize, work: usize) -> Result<(), &'static str> {
    *steps = steps
        .checked_add(work)
        .filter(|&n| n <= 4_000_000)
        .ok_or("C ABI classification work exceeds budget")?;
    Ok(())
}
fn storage(retained: &mut usize, bytes: usize) -> Result<(), &'static str> {
    *retained = retained
        .checked_add(bytes)
        .filter(|&n| n <= 256_000_000)
        .ok_or("C ABI classification exceeds retained budget")?;
    Ok(())
}

fn nullable_scalar(
    layouts: &Layouts,
    layout: &crate::abi::layout::Layout,
    owner: TypeId,
) -> Result<Option<Passing>, &'static str> {
    let Some(niche) = layouts.niche(layout)? else {
        return Ok(None);
    };
    if niche.owner != owner {
        return Err("nullable C ABI encoding belongs to another type");
    }
    if niche.carrier.is_pointer() && layout.size != 8 {
        return Err("wide nullable C ABI requires its explicit aggregate profile");
    }
    Ok(Some(Passing::Scalar(niche.carrier.leaf())))
}
