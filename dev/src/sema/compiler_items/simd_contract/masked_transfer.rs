//! A masked transfer elects either one base address or a vector of pointers.
use super::{Declarations, DefId, Kind, SIMD_VECTOR_REQUIRED, SimdSelection, SimdShape, TypeId};
use crate::{
    sema::values::Reader,
    types::{
        GenericArgs,
        arguments::{Argument, ConstKind, trees::Aggregate},
        parameters::ParameterKind,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemoryOperation {
    Gather,
    Scatter,
    Load,
    Store,
}

impl MemoryOperation {
    pub(crate) const fn contiguous(self) -> bool {
        matches!(self, Self::Load | Self::Store)
    }

    pub(crate) const fn stores(self) -> bool {
        matches!(self, Self::Store | Self::Scatter)
    }

    pub(crate) const fn operands<T: Copy>(self, [first, pointer, third]: [T; 3]) -> [T; 3] {
        if self.contiguous() {
            [third, pointer, first]
        } else {
            [first, pointer, third]
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MemoryAlignment {
    Unaligned,
    Element,
    Vector,
}

#[derive(Clone, Copy)]
pub(crate) struct LaneMemory {
    pub(crate) vector: TypeId,
    pub(crate) value: TypeId,
    pub(crate) pointer: TypeId,
    pub(crate) mask: TypeId,
    pub(crate) mask_bits: u16,
    pub(crate) count: u64,
    pub(crate) alignment: Option<MemoryAlignment>,
}

impl SimdSelection {
    pub(crate) fn masked_memory_lanes(
        &self,
        facts: &Declarations,
        operation: MemoryOperation,
    ) -> Result<LaneMemory, &'static str> {
        let [values, pointers, masks] = operation.operands(self.inputs);
        let store = operation.stores();
        if self.output != if store { TypeId::UNIT } else { values } {
            return Err("masked SIMD memory result differs from its operation");
        }
        let lanes = |ty| match facts.aggregates.simd_shape(&facts.types, ty)? {
            SimdShape::Ready { lane, count } => Ok((lane, count)),
            SimdShape::NotSimd | SimdShape::Pending => Err(SIMD_VECTOR_REQUIRED),
        };
        let (value, count) = lanes(values)?;
        let (pointer, addresses) = if operation.contiguous() {
            (pointers, count)
        } else {
            lanes(pointers)?
        };
        let (mask, flags) = lanes(masks)?;
        if addresses != count || flags != count {
            return Err("masked SIMD memory operands must have the same number of lanes");
        }
        if !matches!(facts.types.kind(pointer), Some(Kind::Pointer { mutable, pointee })
            if pointee == value && (!store || mutable))
        {
            return Err("masked SIMD memory expected pointers to the value lane type");
        }
        let Some(Kind::Primitive(primitive)) = facts.types.kind(mask) else {
            return Err("masked SIMD memory expected an integer mask");
        };
        let (_, mask_bits) = primitive
            .integer()
            .ok_or("masked SIMD memory expected an integer mask")?;
        Ok(LaneMemory {
            vector: values,
            value,
            pointer,
            mask,
            mask_bits,
            count,
            alignment: self.alignment,
        })
    }
}

pub(super) fn alignment(
    facts: &Declarations,
    definition: DefId,
    arguments: GenericArgs,
) -> Result<MemoryAlignment, &'static str> {
    let types = &facts.types;
    let mut arguments = types
        .arguments(arguments)
        .ok_or("SIMD alignment lost its instance")?;
    let Some(Argument::Const(actual)) = arguments.nth(3) else {
        return Err("SIMD memory requires its evaluated alignment argument");
    };
    let Some(Argument::Const(formal)) = facts
        .generics
        .parameters
        .get(&definition)
        .and_then(|parameters| parameters.get(3))
        .map(|parameter| parameter.argument)
    else {
        return Err("SIMD memory lost its declared alignment parameter");
    };
    let Some(ConstKind::Parameter(parameter)) = types.const_kind(formal) else {
        return Err("SIMD memory lost the formal alignment identity");
    };
    let Some(ParameterKind::Const { ty: alignment_type }) =
        types.parameter(parameter).map(|row| row.kind)
    else {
        return Err("SIMD alignment has a different formal kind");
    };
    let Some(Kind::Adt(owner, GenericArgs::EMPTY)) = types.kind(alignment_type) else {
        return Err("SIMD alignment must use its declared enum");
    };
    let Some(ConstKind::Aggregate(actual)) = types.const_kind(actual) else {
        return Err("SIMD alignment requires a concrete const enum");
    };
    let Some(Aggregate::Fields {
        ty,
        variant: Some(index),
        values: [],
    }) = types.aggregate_constant(actual)
    else {
        return Err("SIMD alignment requires a fieldless variant");
    };
    let variants = facts.members.variants(owner);
    if arguments.next().is_some() || ty != alignment_type || variants.len() != 3 {
        return Err("SIMD alignment differs from its declared enum");
    }
    let variant = *variants
        .get(index as usize)
        .ok_or("SIMD alignment variant is unknown")?;
    match Reader::new(facts)
        .discriminant(variant)?
        .map(|(_, bits)| bits)
    {
        Some(0) => Ok(MemoryAlignment::Unaligned),
        Some(1) => Ok(MemoryAlignment::Element),
        Some(2) => Ok(MemoryAlignment::Vector),
        _ => Err("unknown SIMD alignment discriminant"),
    }
}
