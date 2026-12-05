//! Constant mask operations use canonical lanes and the target's packed bit order.
use super::{Constant, Failure, Machine, SimdOperation, SimdSelection};
use crate::{
    sema::{compiler_items::BitmaskCarrier, model::Scalar},
    types::{Kind, Primitive, Store, TypeId, length::Length},
};

pub(super) fn mask_lane(
    value: Constant,
    true_bits: u128,
    error: &'static str,
) -> Result<bool, Failure> {
    let Scalar::Integer(bits) = value.as_scalar()? else {
        return Err(error.into());
    };
    if bits == 0 {
        Ok(false)
    } else if bits & true_bits == true_bits {
        Ok(true)
    } else {
        Err(error.into())
    }
}

fn carrier(types: &Store, ty: TypeId, bytes: u64) -> Result<Option<BitmaskCarrier>, &'static str> {
    // The pinned interpreter accepts any unsigned type wide enough for the mask.
    Ok(match types.kind(ty) {
        Some(Kind::Primitive(primitive))
            if primitive
                .integer()
                .is_some_and(|(signed, width)| !signed && u64::from(width) >= bytes * 8) =>
        {
            Some(BitmaskCarrier::Integer)
        }
        Some(Kind::Array { element, .. } | Kind::ArrayTerm { element, .. })
            if element == TypeId::primitive(Primitive::U8)
                && Length::of(types, ty)?.known() == Some(bytes) =>
        {
            Some(BitmaskCarrier::Bytes)
        }
        _ => None,
    })
}

impl Machine<'_, '_> {
    pub(super) fn const_simd_mask(
        &mut self,
        selected: &SimdSelection,
        input: Constant,
    ) -> Result<Constant, Failure> {
        let (_, width, count) = selected.integer_lanes(self.evaluator.facts())?;
        self.charge(usize::try_from(count).map_err(|_| "SIMD lane count overflow")?)?;
        let lanes = self.evaluator.field(input, 0)?;
        let true_bits = u128::MAX >> (128 - width);
        if let SimdOperation::Reduce { all } = selected.operation {
            let mut result = all;
            for index in 0..count {
                let set = mask_lane(
                    self.evaluator.field(lanes, index)?,
                    true_bits,
                    "source SIMD mask reduction lane must be zero or all ones",
                )?;
                result = if all { result & set } else { result | set };
            }
            return Ok(Constant::scalar(Scalar::Boolean(result)));
        }
        self.const_simd_bitmask(selected.output, lanes, true_bits, count)
    }

    fn const_simd_bitmask(
        &mut self,
        output: TypeId,
        lanes: Constant,
        true_bits: u128,
        count: u64,
    ) -> Result<Constant, Failure> {
        if count > 64 {
            return Err("constant simd_bitmask supports up to 64 lanes".into());
        }
        let bytes = count.div_ceil(8);
        let carrier = carrier(&self.evaluator.facts().types, output, bytes)?
            .ok_or("invalid constant simd_bitmask return type")?;
        let mut packed = 0u64;
        for index in 0..count {
            let set = mask_lane(
                self.evaluator.field(lanes, index)?,
                true_bits,
                "source simd_bitmask lane must be zero or all ones",
            )?;
            packed |= u64::from(set) << index;
        }
        match carrier {
            BitmaskCarrier::Integer => Ok(Constant::scalar(Scalar::Integer(u128::from(packed)))),
            BitmaskCarrier::Bytes => {
                let bytes = usize::try_from(bytes).map_err(|_| "SIMD mask length overflow")?;
                let fields = packed
                    .to_le_bytes()
                    .map(|byte| Constant::scalar(Scalar::Integer(u128::from(byte))));
                self.evaluator.fields(&fields[..bytes], None)
            }
        }
    }

    pub(super) fn const_selection_bits(
        &mut self,
        ty: TypeId,
        value: Constant,
        count: u64,
    ) -> Result<u64, Failure> {
        if count > 64 {
            return Err("constant simd_select_bitmask supports up to 64 lanes".into());
        }
        let bytes = count.div_ceil(8);
        match carrier(&self.evaluator.facts().types, ty, bytes)? {
            Some(BitmaskCarrier::Integer) => {
                let Scalar::Integer(bits) = value.as_scalar()? else {
                    return Err("constant simd_select_bitmask mask is not an integer".into());
                };
                u64::try_from(bits).map_err(|_| "constant SIMD bitmask exceeds 64 bits".into())
            }
            Some(BitmaskCarrier::Bytes) => {
                self.charge(usize::try_from(bytes).map_err(|_| "SIMD mask length overflow")?)?;
                let mut mask = 0;
                for index in 0..bytes {
                    let Scalar::Integer(byte) = self.evaluator.field(value, index)?.as_scalar()?
                    else {
                        return Err(
                            "constant simd_select_bitmask mask element is not a byte".into()
                        );
                    };
                    let byte = u8::try_from(byte)
                        .map_err(|_| "constant SIMD mask element exceeds a byte")?;
                    mask |= u64::from(byte) << (index * 8);
                }
                Ok(mask)
            }
            None => Err("invalid constant simd_select_bitmask mask type".into()),
        }
    }
}
