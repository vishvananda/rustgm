use super::{
    Aggregates, Checker, Graph, Layout, Primitive, Result, SIMD, Shape, Site, Syntax, TypeId,
    TypedCrate, Types, aggregates, array_length, primitive_size,
};
use crate::names::source_bindings::{SimdArithmetic, SimdReduction, SourceIntrinsic};
use crate::names::types::store::List;

impl Checker<'_> {
    pub(in crate::names::types) fn check_foreign_simd_signatures(&self) -> Result<()> {
        let Some(library) = self.library else {
            return Ok(());
        };
        if self.graph.requests_feature("simd_ffi")
            || !self
                .typed
                .aggregates
                .nominals
                .iter()
                .any(|nominal| nominal.repr.simd)
        {
            return Ok(());
        }
        let mut first = None;
        for &def in library.imports.keys() {
            let Some(item) = self.typed.definitions[def.index()] else {
                continue;
            };
            let Shape::Item(_, signature, ..) = self.typed.types.get(item) else {
                continue;
            };
            let Shape::Function {
                parameters, result, ..
            } = self.typed.types.get(signature)
            else {
                unreachable!()
            };
            if let Some(index) = self
                .typed
                .types
                .lists
                .get(parameters)
                .iter()
                .copied()
                .chain(std::iter::once(result))
                .position(|ty| {
                    matches!(self.typed.types.get(ty), Shape::Aggregate(_, nominal, ..)
                    if self.typed.aggregates.nominals[nominal as usize].repr.simd)
                })
                && let Some(source) = self.graph.def(def).site
                && first.is_none_or(|(previous, _, _)| def < previous)
            {
                first = Some((def, source, index));
            }
        }
        if let Some((_, source, index)) = first
            && let Some(crate::syntax::items::ItemKind::Function {
                parameters, result, ..
            }) = self.graph.item_kind_at(source)
        {
            let annotation = self
                .children(source, *parameters)
                .filter_map(|param| self.graph.unwrapped(param))
                .filter_map(|param| match self.syntax(param) {
                    Syntax::Parameter(_, Some(ty)) => Some(param.child(ty)),
                    _ => None,
                })
                .nth(index)
                .or_else(|| result.map(|ty| source.child(ty)))
                .unwrap_or(source);
            return Err(self.error(annotation, "foreign SIMD declaration requires simd_ffi"));
        }
        Ok(())
    }

    pub(in crate::names::types) fn prepare_simd_signature(
        &mut self,
        signature: TypeId,
        site: Site,
    ) -> Result<()> {
        let Shape::Function {
            parameters, result, ..
        } = self.typed.types.get(signature)
        else {
            unreachable!()
        };
        for index in 0..=self.typed.types.lists.get(parameters).len() {
            let ty = self
                .typed
                .types
                .lists
                .get(parameters)
                .get(index)
                .copied()
                .unwrap_or(result);
            let Shape::Aggregate(_, nominal, _, arguments) = self.typed.types.get(ty) else {
                continue;
            };
            if arguments == List::EMPTY
                || !self.typed.aggregates.nominals[nominal as usize].repr.simd
            {
                continue;
            }
            if !self.typed.aggregates.has_applied_fields(ty) {
                self.prepare_application(ty)?;
            }
            let field = self.typed.aggregates.variants(nominal)[0].fields.start;
            if self.typed.aggregates.applied_field(ty, field) == Some(None) {
                self.resolve_applied_field(site, ty, field)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct FixedVector {
    pub(in crate::names::types) variant: u32,
    pub(in crate::names::types) lane: TypeId,
    pub(in crate::names::types) width: u32,
    pub(in crate::names::types) count: u32,
}

pub(in crate::names::types) enum Alignment {
    Unaligned,
    Element,
    Vector,
}

pub(in crate::names::types) fn masked_alignment(
    typed: &TypedCrate,
    item: TypeId,
) -> std::result::Result<Alignment, &'static str> {
    use super::super::declarations::generics::{Argument, ConstArgument};
    const ERROR: &str = "SIMD memory alignment requires a concrete SimdAlign argument";
    let Shape::Item(_, _, arguments, _) = typed.types.get(item) else {
        unreachable!()
    };
    let Some(&Argument::Const(ConstArgument::Variant { ty, ordinal })) =
        typed.types.arguments.get(arguments).last()
    else {
        return Err(ERROR);
    };
    let variant = typed.const_unit_variant(ty, ordinal).ok_or(ERROR)?;
    match typed.aggregates.discriminant(variant) {
        0 => Ok(Alignment::Unaligned),
        1 => Ok(Alignment::Element),
        2 => Ok(Alignment::Vector),
        _ => Err(ERROR),
    }
}

pub(in crate::names::types) fn lane_intrinsic(
    types: &Types,
    aggregates: &Aggregates,
    signature: TypeId,
    operation: SourceIntrinsic,
) -> std::result::Result<FixedVector, &'static str> {
    use SourceIntrinsic::{SimdExtract, SimdExtractDyn, SimdInsert, SimdInsertDyn, SimdSplat};
    let Shape::Function {
        parameters, result, ..
    } = types.get(signature)
    else {
        unreachable!()
    };
    let inputs = types.lists.get(parameters);
    let (vector, lane) = match operation {
        SimdSplat => (result, inputs[0]),
        SimdInsert | SimdInsertDyn => (inputs[0], inputs[2]),
        SimdExtract | SimdExtractDyn => (inputs[0], result),
        _ => unreachable!(),
    };
    let plan = fixed_vector(types, aggregates, vector)?;
    if plan.lane != lane {
        return Err("SIMD intrinsic lane type does not match the vector element");
    }
    Ok(plan)
}

pub(in crate::names::types) fn arithmetic_intrinsic(
    types: &Types,
    aggregates: &Aggregates,
    vector: TypeId,
    operation: SimdArithmetic,
) -> std::result::Result<FixedVector, &'static str> {
    let plan = fixed_vector(types, aggregates, vector)?;
    match types.get(plan.lane) {
        Shape::Primitive(Primitive::Integer(_)) if !operation.requires_float() => Ok(plan),
        Shape::Primitive(Primitive::Float(_)) if !operation.requires_integer() => Ok(plan),
        _ if operation.requires_integer() => Err("SIMD intrinsic requires integer lanes"),
        _ if operation.requires_float() => Err("SIMD intrinsic requires floating-point lanes"),
        _ => Err("SIMD arithmetic requires integer or floating-point lanes"),
    }
}

pub(in crate::names::types) fn conversion_intrinsic(
    types: &Types,
    aggregates: &Aggregates,
    input: TypeId,
    result: TypeId,
) -> std::result::Result<(FixedVector, FixedVector), &'static str> {
    let (input, result) = (
        fixed_vector(types, aggregates, input)?,
        fixed_vector(types, aggregates, result)?,
    );
    if input.count != result.count {
        return Err("SIMD cast requires equal lane counts");
    }
    if !numeric_lane(types, input.lane) || !numeric_lane(types, result.lane) {
        return Err("SIMD numeric cast requires integer or floating-point lanes");
    }
    Ok((input, result))
}

pub(in crate::names::types) fn comparison_intrinsic(
    types: &Types,
    aggregates: &Aggregates,
    input: TypeId,
    result: TypeId,
) -> std::result::Result<(FixedVector, FixedVector), &'static str> {
    let (input, result) = (
        fixed_vector(types, aggregates, input)?,
        fixed_vector(types, aggregates, result)?,
    );
    if !numeric_lane(types, input.lane) {
        return Err("SIMD comparison requires integer or floating-point input lanes");
    }
    if input.count != result.count
        || input.width != result.width
        || !matches!(
            types.get(result.lane),
            Shape::Primitive(Primitive::Integer(_))
        )
    {
        return Err("SIMD comparison requires an integer mask with matching lane count and width");
    }
    Ok((input, result))
}

pub(in crate::names::types) fn reduction_intrinsic(
    types: &Types,
    aggregates: &Aggregates,
    input: TypeId,
    result: TypeId,
    reduction: SimdReduction,
) -> std::result::Result<FixedVector, &'static str> {
    let input = fixed_vector(types, aggregates, input)?;
    let integer = matches!(
        types.get(input.lane),
        Shape::Primitive(Primitive::Integer(_))
    );
    if !integer && (reduction.requires_integer() || !numeric_lane(types, input.lane)) {
        return Err("SIMD reduction does not support the input element type");
    }
    if !matches!(reduction, SimdReduction::Mask { .. }) && input.lane != result {
        return Err("SIMD reduction result must match the input element type");
    }
    Ok(input)
}

fn numeric_lane(types: &Types, lane: TypeId) -> bool {
    matches!(
        types.get(lane),
        Shape::Primitive(Primitive::Integer(_) | Primitive::Float(_))
    )
}

pub(in crate::names::types) fn mask_intrinsic(
    types: &Types,
    aggregates: &Aggregates,
    signature: TypeId,
    operation: SourceIntrinsic,
) -> std::result::Result<(FixedVector, Option<FixedVector>), &'static str> {
    use SourceIntrinsic::{SimdBitmask, SimdSelect, SimdSelectBitmask};
    let Shape::Function {
        parameters, result, ..
    } = types.get(signature)
    else {
        unreachable!()
    };
    let inputs = types.lists.get(parameters);
    let vector = fixed_vector(
        types,
        aggregates,
        if operation == SimdBitmask {
            inputs[0]
        } else {
            result
        },
    )?;
    match operation {
        SimdBitmask => {
            if !matches!(
                types.get(vector.lane),
                Shape::Primitive(Primitive::Integer(_))
            ) {
                return Err("SIMD bitmask requires an integer vector");
            }
            check_packed_mask(types, result, vector.count, false)?;
            Ok((vector, None))
        }
        SimdSelect => {
            let mask = integer_mask(
                types,
                aggregates,
                inputs[0],
                vector.count,
                "SIMD selection requires an integer mask with the same lane count as the value",
            )?;
            Ok((vector, Some(mask)))
        }
        SimdSelectBitmask => {
            check_packed_mask(types, inputs[0], vector.count, true)?;
            Ok((vector, None))
        }
        _ => unreachable!(),
    }
}

fn check_packed_mask(
    types: &Types,
    ty: TypeId,
    lanes: u32,
    selecting: bool,
) -> std::result::Result<(), &'static str> {
    use crate::literal::number::IntType::{Isize, U8, Usize};
    let bytes = lanes.div_ceil(8);
    let valid = match types.get(ty) {
        Shape::Primitive(Primitive::Integer(kind)) => {
            !matches!(kind, Isize | Usize)
                && (selecting || !kind.is_signed())
                && kind.width() >= lanes
        }
        Shape::Array(lane, length) => {
            lane == Primitive::Integer(U8).ty() && array_length(length) == u64::from(bytes)
        }
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err("SIMD packed mask type or size does not match the lane count")
    }
}

pub(in crate::names::types) fn pointer_intrinsic(
    types: &Types,
    aggregates: &Aggregates,
    signature: TypeId,
    operation: SourceIntrinsic,
) -> std::result::Result<(FixedVector, FixedVector, TypeId), &'static str> {
    use crate::literal::number::IntType::{Isize, Usize};
    use SourceIntrinsic::{
        SimdArithOffset, SimdCastPtr, SimdExposeProvenance, SimdWithExposedProvenance,
    };
    let Shape::Function {
        parameters, result, ..
    } = types.get(signature)
    else {
        unreachable!()
    };
    let parameters = types.lists.get(parameters);
    let input = fixed_vector(types, aggregates, parameters[0])?;
    let other_ty = if operation == SimdArithOffset {
        parameters[1]
    } else {
        result
    };
    let other = fixed_vector(types, aggregates, other_ty)?;
    if input.count != other.count {
        return Err("SIMD pointer operation requires matching lane counts");
    }
    match (operation, types.get(input.lane), types.get(other.lane)) {
        (
            SimdArithOffset,
            Shape::Pointer(_, pointee),
            Shape::Primitive(Primitive::Integer(Isize | Usize)),
        ) => Ok((input, other, pointee)),
        (SimdCastPtr, Shape::Pointer(..), Shape::Pointer(_, pointee)) => {
            Ok((input, other, pointee))
        }
        (
            SimdExposeProvenance,
            Shape::Pointer(_, pointee),
            Shape::Primitive(Primitive::Integer(Usize)),
        )
        | (
            SimdWithExposedProvenance,
            Shape::Primitive(Primitive::Integer(Usize)),
            Shape::Pointer(_, pointee),
        ) => Ok((input, other, pointee)),
        _ => Err("SIMD pointer operation has incompatible pointer or integer lane types"),
    }
}

pub(in crate::names::types) fn shuffle_intrinsic(
    types: &Types,
    aggregates: &Aggregates,
    input: TypeId,
    indices: TypeId,
    result: TypeId,
) -> std::result::Result<(FixedVector, FixedVector), &'static str> {
    let input = fixed_vector(types, aggregates, input)?;
    let indices = fixed_vector(types, aggregates, indices)
        .map_err(|_| "SIMD shuffle indices require a repr(simd) vector of u32")?;
    let result = fixed_vector(types, aggregates, result)?;
    if indices.lane != Primitive::Integer(crate::literal::number::IntType::U32).ty() {
        return Err("SIMD shuffle indices require a repr(simd) vector of u32");
    }
    if input.lane != result.lane || indices.count != result.count {
        return Err("SIMD shuffle result must match the input element type and index count");
    }
    Ok((input, result))
}

pub(in crate::names::types) fn memory_intrinsic(
    types: &Types,
    aggregates: &Aggregates,
    (value, pointers, mask): (TypeId, TypeId, TypeId),
    operation: SourceIntrinsic,
) -> std::result::Result<(FixedVector, FixedVector), &'static str> {
    let value = fixed_vector(types, aggregates, value)?;
    let mask = memory_mask(types, aggregates, mask, value.count)?;
    let pointer = if operation.simd_masked_memory() {
        pointers
    } else {
        let pointers = fixed_vector(types, aggregates, pointers)?;
        if pointers.count != value.count {
            return Err("SIMD memory pointers must match the value lane count");
        }
        pointers.lane
    };
    if !matches!(
        types.get(pointer), Shape::Pointer(mutable, lane) if lane == value.lane && (!operation.simd_writes() || mutable),
    ) {
        return Err("SIMD memory pointer must match the value lane type and access");
    }
    Ok((value, mask))
}

pub(in crate::names::types) fn memory_operands<T: Copy>(
    operation: SourceIntrinsic,
    args: &[T],
) -> (T, T, T) {
    if operation.simd_masked_memory() {
        (args[2], args[1], args[0])
    } else {
        (args[0], args[1], args[2])
    }
}

fn memory_mask(
    types: &Types,
    aggregates: &Aggregates,
    mask: TypeId,
    count: u32,
) -> std::result::Result<FixedVector, &'static str> {
    integer_mask(
        types,
        aggregates,
        mask,
        count,
        "SIMD memory requires an integer mask with the same lane count as the value",
    )
}

fn integer_mask(
    types: &Types,
    aggregates: &Aggregates,
    mask: TypeId,
    count: u32,
    message: &'static str,
) -> std::result::Result<FixedVector, &'static str> {
    let mask = fixed_vector(types, aggregates, mask)?;
    (mask.count == count
        && matches!(
            types.get(mask.lane),
            Shape::Primitive(Primitive::Integer(_))
        ))
    .then_some(mask)
    .ok_or(message)
}

pub(in crate::names::types) fn fixed_vector(
    types: &Types,
    aggregates: &Aggregates,
    vector: TypeId,
) -> std::result::Result<FixedVector, &'static str> {
    let Shape::Aggregate(_, nominal, ..) = types.get(vector) else {
        return Err("SIMD intrinsic requires a repr(simd) vector");
    };
    let nominal_type = &aggregates.nominals[nominal as usize];
    if !nominal_type.repr.simd {
        return Err("SIMD intrinsic requires a repr(simd) vector");
    }
    let (lane, width, count) = lane_shape(types, aggregates, vector, nominal)?;
    let (Some(width), Some(count)) = (width, count) else {
        return Err("SIMD layout needs a concrete lane type and count");
    };
    if nominal_type.repr.simd_limit != 0 && count > u32::from(nominal_type.repr.simd_limit) {
        return Err("SIMD lane count exceeds the declared monomorphization limit");
    }
    Ok(FixedVector {
        variant: nominal_type.variants.start,
        lane,
        width,
        count,
    })
}

pub(in crate::names::types) fn lanes(
    types: &Types,
    aggregates: &Aggregates,
    graph: &Graph,
    ty: TypeId,
    index: u32,
) -> Result<(Option<u32>, Option<u32>)> {
    lane_shape(types, aggregates, ty, index)
        .map(|(_, width, count)| (width, count))
        .map_err(|message| {
            graph.type_diagnostic(aggregates.nominals[index as usize].source, message)
        })
}

fn lane_shape(
    types: &Types,
    aggregates: &Aggregates,
    ty: TypeId,
    index: u32,
) -> std::result::Result<(TypeId, Option<u32>, Option<u32>), &'static str> {
    let nominal = &aggregates.nominals[index as usize];
    if nominal.is_enum || nominal.is_union {
        return Err("SIMD representation requires a struct");
    }
    let [variant] = aggregates.variants(index) else {
        unreachable!()
    };
    let mut fields = variant.fields.clone();
    let field = fields
        .next()
        .filter(|_| fields.is_empty())
        .ok_or("SIMD representation requires exactly one array field")?;
    let (element, count) = match types.get(aggregates.field_type(ty, field)) {
        Shape::Array(element, length) => {
            let count = array_length(length);
            if !(1..=u64::from(aggregates::MAX_SIMD_LANES)).contains(&count) {
                return Err("SIMD lane count must be between 1 and 32768");
            }
            (
                element,
                Some(u32::try_from(count).map_err(|_| "SIMD lane count exceeds representation")?),
            )
        }
        Shape::DependentArray(element, _) => (element, None),
        _ => return Err("SIMD representation requires an array field"),
    };
    let width = match types.get(element) {
        Shape::Primitive(kind @ (Primitive::Integer(_) | Primitive::Float(_))) => {
            Some(primitive_size(kind))
        }
        Shape::Pointer(_, pointee) if types.thin_pointee(pointee) => Some(8),
        _ if types.has_parameters(element) || types.contains_projection(element) => None,
        _ => {
            return Err(
                "SIMD declaration lane must be an integer, float, raw pointer or parameter",
            );
        }
    };
    Ok((element, width, count))
}

pub(super) fn layout(
    types: &Types,
    aggregates: &Aggregates,
    graph: &Graph,
    ty: TypeId,
    index: u32,
) -> Result<Layout> {
    let nominal = &aggregates.nominals[index as usize];
    let (Some(width), Some(count)) = lanes(types, aggregates, graph, ty, index)? else {
        return Err(graph.type_diagnostic(
            nominal.source,
            "SIMD layout needs a concrete lane type and count",
        ));
    };
    if nominal.repr.simd_limit != 0 && count > u32::from(nominal.repr.simd_limit) {
        return Err(graph.type_diagnostic(
            nominal.source,
            "SIMD lane count exceeds the declared monomorphization limit",
        ));
    }
    let bytes = width * count;
    let (size, align) = if nominal.repr.packed != 0 {
        (bytes, width)
    } else {
        let rounded = bytes.next_power_of_two();
        (rounded, rounded)
    };
    let mut layout = Layout::scalar(align);
    layout.size = u64::from(size);
    layout.flags |= SIMD;
    Ok(layout)
}
