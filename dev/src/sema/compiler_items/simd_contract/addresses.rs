//! Address lanes use the selected scalar types and keep their pointer operation.
use super::{
    Declarations, Kind, Primitive, SIMD_VECTOR_REQUIRED, SimdSelection, SimdShape, TypeId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AddressOperation {
    Offset,
    Cast,
    Expose,
    Recover,
}

impl AddressOperation {
    pub(super) const fn arity(self) -> usize {
        if matches!(self, Self::Offset) { 2 } else { 1 }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct AddressLanes {
    pub(crate) source: TypeId,
    pub(crate) result: TypeId,
    pub(crate) element: Option<TypeId>,
    pub(crate) count: u64,
}

impl SimdSelection {
    pub(crate) fn address_lanes(
        &self,
        facts: &Declarations,
        operation: AddressOperation,
    ) -> Result<AddressLanes, &'static str> {
        let lane = |ty| match facts.aggregates.simd_shape(&facts.types, ty)? {
            SimdShape::Ready { lane, count } => Ok((lane, count)),
            _ => Err(SIMD_VECTOR_REQUIRED),
        };
        let pointer = |ty| match facts.types.kind(ty) {
            Some(Kind::Pointer { pointee, .. }) if facts.types.is_sized(pointee) == Some(true) => {
                Some(pointee)
            }
            _ => None,
        };
        let (source, count) = lane(self.inputs[0])?;
        let (result, output_count) = lane(self.output)?;
        if count != output_count {
            return Err("SIMD address inputs and result must have equal lane counts");
        }
        let usize = TypeId::primitive(Primitive::Usize);
        let element = match operation {
            AddressOperation::Cast if pointer(source).is_some() && pointer(result).is_some() => {
                None
            }
            AddressOperation::Expose if pointer(source).is_some() && result == usize => None,
            AddressOperation::Recover if source == usize && pointer(result).is_some() => None,
            AddressOperation::Offset if self.inputs[0] == self.output => {
                let element = pointer(source).ok_or("SIMD offset requires a sized pointee")?;
                let (offset, offsets) = lane(self.inputs[1])?;
                if count != offsets
                    || !matches!(
                        facts.types.kind(offset),
                        Some(Kind::Primitive(Primitive::Isize | Primitive::Usize))
                    )
                {
                    return Err("SIMD offset requires one machine-word displacement per pointer");
                }
                Some(element)
            }
            _ => return Err("SIMD address operation has incompatible input and result lanes"),
        };
        Ok(AddressLanes {
            source,
            result,
            element,
            count,
        })
    }
}
