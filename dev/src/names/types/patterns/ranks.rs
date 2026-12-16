use crate::literal::number::FloatType;
use crate::names::types::FactResult;
use crate::source::Missing;

use super::super::store::Primitive;

#[derive(Clone, Copy, Default)]
pub(in crate::names::types) struct Ranks {
    pub(in crate::names::types) low: u128,
    pub(in crate::names::types) high: u128,
}

pub(in crate::names::types) fn rank(ty: Primitive, bits: u128) -> Option<u128> {
    Some(match ty {
        Primitive::Char => bits - if bits >= 0xe000 { 0x800 } else { 0 },
        Primitive::Integer(kind) if kind.is_signed() => bits ^ (1 << (kind.width() - 1)),
        Primitive::Bool | Primitive::Integer(_) => bits,
        Primitive::Float(kind) => {
            let (sign, inf) = float_parts(kind);
            let magnitude = bits & (sign - 1);
            if magnitude > inf {
                return None;
            }
            if bits & sign != 0 {
                inf - magnitude
            } else {
                inf + magnitude
            }
        }
        Primitive::Str => return None,
    })
}

pub(in crate::names::types) fn bits(ty: Primitive, rank: u128) -> u128 {
    match ty {
        Primitive::Char => rank + if rank >= 0xd800 { 0x800 } else { 0 },
        Primitive::Integer(kind) if kind.is_signed() => rank ^ (1 << (kind.width() - 1)),
        Primitive::Bool | Primitive::Integer(_) => rank,
        Primitive::Float(kind) => {
            let (sign, inf) = float_parts(kind);
            if rank < inf {
                sign | (inf - rank)
            } else {
                rank - inf
            }
        }
        Primitive::Str => unreachable!(),
    }
}

pub(in crate::names::types) fn scalar_limit(ty: Primitive, member: &str) -> Option<u128> {
    match (ty, member) {
        (Primitive::Integer(kind), "MAX") => {
            Some(u128::MAX >> (128 - kind.width() + u32::from(kind.is_signed())))
        }
        (Primitive::Integer(kind), "MIN") => Some(if kind.is_signed() {
            1u128 << (kind.width() - 1)
        } else {
            0
        }),
        (Primitive::Char, "MAX") => Some(u128::from(u32::from(char::MAX))),
        (Primitive::Float(kind), "MAX" | "MIN") => {
            let (sign, infinity) = float_parts(kind);
            let finite = infinity - 1;
            Some(if member == "MIN" {
                sign | finite
            } else {
                finite
            })
        }
        _ => None,
    }
}

pub(in crate::names::types) fn numeric_max(ty: Primitive) -> Option<u128> {
    Some(match ty {
        Primitive::Bool => 1,
        Primitive::Char => 0x10_f7ff,
        Primitive::Integer(kind) => u128::MAX >> (128 - kind.width()),
        Primitive::Float(kind) => float_parts(kind).1 * 2,
        Primitive::Str => return None,
    })
}

pub(super) fn maximum(ty: Primitive) -> Option<u128> {
    numeric_max(ty).map(|max| max + u128::from(matches!(ty, Primitive::Float(_))))
}

pub(in crate::names::types) fn describe(ty: Primitive, rank: u128) -> FactResult<String> {
    if matches!(ty, Primitive::Float(_)) && Some(rank) == maximum(ty) {
        return Ok("NaN".into());
    }
    let bits = bits(ty, rank);
    Ok(match ty {
        Primitive::Bool => (bits != 0).to_string(),
        Primitive::Char => format!(
            "{:?}",
            u32::try_from(bits)
                .ok()
                .and_then(char::from_u32)
                .ok_or(Missing("character pattern rank"))?
        ),
        Primitive::Integer(kind) if kind.is_signed() => {
            let shift = 128 - kind.width();
            (i128::from_ne_bytes((bits << shift).to_ne_bytes()) >> shift).to_string()
        }
        Primitive::Float(FloatType::F32) => {
            f32::from_bits(u32::try_from(bits).map_err(|_| Missing("f32 pattern rank"))?)
                .to_string()
        }
        Primitive::Float(FloatType::F64) => {
            f64::from_bits(u64::try_from(bits).map_err(|_| Missing("f64 pattern rank"))?)
                .to_string()
        }
        Primitive::Float(_) => format!("0x{bits:x}"),
        _ => bits.to_string(),
    })
}

fn float_parts(kind: FloatType) -> (u128, u128) {
    let sign = 1 << (kind.hex_digits() * 4 - 1);
    let inf = match kind {
        FloatType::F16 => 0x7c00,
        FloatType::F32 => 0x7f80_0000,
        FloatType::F64 => 0x7ff0_0000_0000_0000,
        FloatType::F128 => 0x7fff_u128 << 112,
    };
    (sign, inf)
}
