//! Target-width constant arithmetic consumes the scalar operations already selected by inference.
use super::values::{Failure, Overflow};
use crate::{
    lex::token::Punctuation as Op,
    literal::value::FloatBits,
    sema::model::{Cast, Scalar},
    syntax::ast::Unary,
    types::Primitive,
};

pub(super) fn mask(width: u16) -> u128 {
    u128::MAX >> (128 - width)
}
fn signed(bits: u128, width: u16) -> i128 {
    i128::from_ne_bytes((bits << (128 - width)).to_ne_bytes()) >> (128 - width)
}
fn bits(value: i128) -> u128 {
    u128::from_ne_bytes(value.to_ne_bytes())
}
fn minimum(width: u16) -> i128 {
    signed(1_u128 << (width - 1), width)
}
fn maximum(width: u16) -> i128 {
    i128::from_ne_bytes(((1_u128 << (width - 1)) - 1).to_ne_bytes())
}
pub(super) fn saturating(
    op: Op,
    ty: Primitive,
    left: Scalar,
    right: Scalar,
) -> Result<Scalar, Failure> {
    let (Scalar::Integer(left), Scalar::Integer(right)) = (left, right) else {
        return Err(Failure::Invalid("saturation requires integer operands"));
    };
    let (is_signed, width) = ty.integer().ok_or("saturation requires an integer type")?;
    let value = if is_signed {
        let left = signed(left, width);
        let right = signed(right, width);
        let result = match op {
            Op::Plus => left.saturating_add(right),
            Op::Minus => left.saturating_sub(right),
            _ => return Err(Failure::Invalid("invalid saturating arithmetic operation")),
        };
        bits(result.clamp(minimum(width), maximum(width)))
    } else {
        match op {
            Op::Plus => left.saturating_add(right).min(mask(width)),
            Op::Minus => left.saturating_sub(right),
            _ => return Err(Failure::Invalid("invalid saturating arithmetic operation")),
        }
    };
    Ok(Scalar::Integer(value & mask(width)))
}
pub(super) fn successor(ty: Primitive, value: u128) -> Option<u128> {
    let (signed, width) = ty.integer()?;
    let max = if signed {
        (1_u128 << (width - 1)) - 1
    } else {
        mask(width)
    };
    (value != max).then(|| value.wrapping_add(1) & mask(width))
}
pub(super) fn unary(
    op: Unary,
    ty: Primitive,
    value: Scalar,
    literal: bool,
    overflow: Overflow,
) -> Result<Scalar, Failure> {
    Ok(match (op, value) {
        (Unary::Not, Scalar::Boolean(value)) => Scalar::Boolean(!value),
        (Unary::Not, Scalar::Integer(value)) => {
            let (_, width) = ty.integer().ok_or("missing integer operand type")?;
            Scalar::Integer(!value & mask(width))
        }
        (Unary::Negate, Scalar::Integer(value)) => {
            let (is_signed, width) = ty.integer().ok_or("missing integer operand type")?;
            if !is_signed {
                return Err(Failure::Invalid("unsigned constant negation"));
            }
            if literal && value == 1_u128 << (width - 1) {
                return Ok(Scalar::Integer(value));
            }
            if overflow == Overflow::Wrapping {
                return Ok(Scalar::Integer(
                    bits(signed(value, width).wrapping_neg()) & mask(width),
                ));
            }
            let value = signed(value, width)
                .checked_neg()
                .filter(|v| *v <= maximum(width))
                .ok_or(Failure::Fault("constant negation overflows"))?;
            Scalar::Integer(bits(value) & mask(width))
        }
        (Unary::Negate, Scalar::Float(FloatBits::F16(value))) => {
            Scalar::Float(FloatBits::F16(value ^ (1 << 15)))
        }
        (Unary::Negate, Scalar::Float(FloatBits::F128 { low, high })) => {
            Scalar::Float(FloatBits::F128 {
                low,
                high: high ^ (1 << 63),
            })
        }
        (Unary::Negate, Scalar::Float(FloatBits::F32(value))) => {
            Scalar::Float(FloatBits::F32(value ^ (1 << 31)))
        }
        (Unary::Negate, Scalar::Float(FloatBits::F64(value))) => {
            Scalar::Float(FloatBits::F64(value ^ (1 << 63)))
        }
        _ => {
            return Err(Failure::Invalid(
                "unsupported selected constant unary operation",
            ));
        }
    })
}
fn comparison<T: Copy + PartialEq + PartialOrd>(op: Op, left: T, right: T) -> Option<bool> {
    Some(match op {
        Op::EqualEqual => left == right,
        Op::BangEqual => left != right,
        Op::Less => left < right,
        Op::LessEqual => left <= right,
        Op::Greater => left > right,
        Op::GreaterEqual => left >= right,
        _ => return None,
    })
}
/// A NaN that compile-time arithmetic produces is the positive quiet NaN of its
/// width, whatever the host or an operand's payload would give. Values that are
/// only copied, reinterpreted or negated never pass through here.
fn single(value: f32) -> FloatBits {
    FloatBits::F32(if value.is_nan() {
        0x7fc0_0000
    } else {
        value.to_bits()
    })
}
fn double(value: f64) -> FloatBits {
    FloatBits::F64(if value.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        value.to_bits()
    })
}
fn numeric<T>(op: Op, left: T, right: T) -> Result<T, Failure>
where
    T: std::ops::Add<Output = T>
        + std::ops::Sub<Output = T>
        + std::ops::Mul<Output = T>
        + std::ops::Div<Output = T>
        + std::ops::Rem<Output = T>,
{
    Ok(match op {
        Op::Plus => left + right,
        Op::Minus => left - right,
        Op::Star => left * right,
        Op::Slash => left / right,
        Op::Percent => left % right,
        _ => {
            return Err(Failure::Invalid(
                "unsupported selected floating constant operation",
            ));
        }
    })
}
pub(super) fn binary(
    op: Op,
    ty: Primitive,
    left: Scalar,
    right: Scalar,
    overflow: Overflow,
) -> Result<Scalar, Failure> {
    if matches!(ty, Primitive::F16 | Primitive::F128) {
        if let (Op::Slash | Op::Star, Scalar::Float(left), Scalar::Float(right)) = (op, left, right)
        {
            return super::interchange_arithmetic::binary(op, ty, left, right).map(Scalar::Float);
        }
        return Err(Failure::Invalid(
            "wide floating constant arithmetic is not implemented",
        ));
    }
    match (left, right) {
        (Scalar::Integer(left), Scalar::Integer(right)) => integer(op, ty, left, right, overflow),
        (Scalar::Boolean(left), Scalar::Boolean(right)) => {
            let value = comparison(op, left, right)
                .or(match op {
                    Op::And | Op::AndAnd => Some(left & right),
                    Op::Or | Op::OrOr => Some(left | right),
                    Op::Caret => Some(left ^ right),
                    _ => None,
                })
                .ok_or("unsupported selected boolean constant operation")?;
            Ok(Scalar::Boolean(value))
        }
        (Scalar::Character(left), Scalar::Character(right)) => comparison(op, left, right)
            .map(Scalar::Boolean)
            .ok_or(Failure::Invalid(
                "unsupported selected character constant operation",
            )),
        (Scalar::Float(FloatBits::F32(left)), Scalar::Float(FloatBits::F32(right))) => {
            let (left, right) = (f32::from_bits(left), f32::from_bits(right));
            if let Some(value) = comparison(op, left, right) {
                return Ok(Scalar::Boolean(value));
            }
            Ok(Scalar::Float(single(numeric(op, left, right)?)))
        }
        (Scalar::Float(FloatBits::F64(left)), Scalar::Float(FloatBits::F64(right))) => {
            let (left, right) = (f64::from_bits(left), f64::from_bits(right));
            if let Some(value) = comparison(op, left, right) {
                return Ok(Scalar::Boolean(value));
            }
            Ok(Scalar::Float(double(numeric(op, left, right)?)))
        }
        _ => Err(Failure::Invalid("mismatched selected constant operands")),
    }
}
fn integer(
    op: Op,
    ty: Primitive,
    left: u128,
    right: u128,
    overflow: Overflow,
) -> Result<Scalar, Failure> {
    let (is_signed, width) = ty.integer().ok_or("missing constant integer type")?;
    let comparison = if is_signed {
        comparison(op, signed(left, width), signed(right, width))
    } else {
        comparison(op, left, right)
    };
    if let Some(value) = comparison {
        return Ok(Scalar::Boolean(value));
    }
    let value = match op {
        Op::And => left & right,
        Op::Or => left | right,
        Op::Caret => left ^ right,
        Op::ShiftLeft | Op::ShiftRight => {
            // A negative signed RHS has a high target-width bit and fails this
            // range check too. The RHS may have a different integer type.
            if right >= u128::from(width) && overflow == Overflow::Checked {
                return Err(Failure::Fault("constant shift amount is out of range"));
            }
            let right = right % u128::from(width);
            let amount = u32::try_from(right).map_err(|_| "invalid shift amount")?;
            match op {
                Op::ShiftLeft => left << amount,
                _ if is_signed => bits(signed(left, width) >> amount),
                _ => left >> amount,
            }
        }
        Op::Plus | Op::Minus | Op::Star if overflow == Overflow::Wrapping => match op {
            Op::Plus => left.wrapping_add(right),
            Op::Minus => left.wrapping_sub(right),
            _ => left.wrapping_mul(right),
        },
        _ if is_signed => {
            let (left, right) = (signed(left, width), signed(right, width));
            let value = match op {
                Op::Plus => left.checked_add(right),
                Op::Minus => left.checked_sub(right),
                Op::Star => left.checked_mul(right),
                Op::Slash => left.checked_div(right),
                Op::Percent => left.checked_rem(right),
                _ => {
                    return Err(Failure::Invalid(
                        "unsupported selected integer constant operation",
                    ));
                }
            }
            .filter(|v| *v >= minimum(width) && *v <= maximum(width))
            .ok_or(Failure::Fault(
                "constant integer arithmetic overflows or divides by zero",
            ))?;
            // Narrow signed MIN / -1 and MIN % -1 both overflow in Rust.
            if matches!(op, Op::Slash | Op::Percent) && left == minimum(width) && right == -1 {
                return Err(Failure::Fault("constant signed division overflows"));
            }
            bits(value)
        }
        _ => match op {
            Op::Plus => left.checked_add(right),
            Op::Minus => left.checked_sub(right),
            Op::Star => left.checked_mul(right),
            Op::Slash => left.checked_div(right),
            Op::Percent => left.checked_rem(right),
            _ => {
                return Err(Failure::Invalid(
                    "unsupported selected integer constant operation",
                ));
            }
        }
        .filter(|v| *v <= mask(width))
        .ok_or(Failure::Fault(
            "constant integer arithmetic overflows or divides by zero",
        ))?,
    };
    Ok(Scalar::Integer(value & mask(width)))
}
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    reason = "These conversions implement Rust numeric casts: IEEE rounding and saturating float-to-integer conversion"
)]
pub(super) fn cast(
    kind: Cast,
    source: Primitive,
    target: Primitive,
    value: Scalar,
) -> Result<Scalar, Failure> {
    if matches!(source, Primitive::F16 | Primitive::F128)
        || matches!(target, Primitive::F16 | Primitive::F128)
    {
        return super::interchange_casts::cast(kind, source, target, value);
    }
    match (kind, value) {
        (Cast::IntegerToInteger, Scalar::Integer(value)) => {
            let (is_signed, width) = source.integer().ok_or("missing cast source type")?;
            let (_, target_width) = target.integer().ok_or("missing cast target type")?;
            Ok(Scalar::Integer(
                (if is_signed {
                    bits(signed(value, width))
                } else {
                    value
                }) & mask(target_width),
            ))
        }
        (Cast::BoolToInteger, Scalar::Boolean(value)) => Ok(Scalar::Integer(u128::from(value))),
        (Cast::CharToInteger, Scalar::Character(value)) => {
            let (_, width) = target.integer().ok_or("missing character cast target")?;
            Ok(Scalar::Integer(u128::from(u32::from(value)) & mask(width)))
        }
        (Cast::U8ToChar, Scalar::Integer(value)) => Ok(Scalar::Character(char::from(
            u8::try_from(value).map_err(|_| "invalid u8 character cast")?,
        ))),
        (Cast::Identity, value) => Ok(value),
        (Cast::IntegerToFloat, Scalar::Integer(value)) => {
            let (is_signed, width) = source.integer().ok_or("missing floating cast source")?;
            Ok(Scalar::Float(match target {
                Primitive::F32 => FloatBits::F32(
                    (if is_signed {
                        signed(value, width) as f32
                    } else {
                        value as f32
                    })
                    .to_bits(),
                ),
                Primitive::F64 => FloatBits::F64(
                    (if is_signed {
                        signed(value, width) as f64
                    } else {
                        value as f64
                    })
                    .to_bits(),
                ),
                _ => return Err(Failure::Invalid("invalid floating cast target")),
            }))
        }
        (Cast::FloatToInteger, Scalar::Float(value)) => {
            let value = match value {
                FloatBits::F32(v) => f64::from(f32::from_bits(v)),
                FloatBits::F64(v) => f64::from_bits(v),
                _ => {
                    return Err(Failure::Invalid(
                        "wide floating constant casts are not implemented",
                    ));
                }
            };
            let (is_signed, width) = target.integer().ok_or("missing floating cast target")?;
            Ok(Scalar::Integer(if is_signed {
                bits((value as i128).clamp(minimum(width), maximum(width))) & mask(width)
            } else {
                (value as u128).min(mask(width))
            }))
        }
        (Cast::FloatToFloat, Scalar::Float(value)) => Ok(Scalar::Float(match (value, target) {
            (FloatBits::F32(v), Primitive::F64) => double(f64::from(f32::from_bits(v))),
            (FloatBits::F64(v), Primitive::F32) => single(f64::from_bits(v) as f32),
            (value, _) => value,
        })),
        _ => Err(Failure::Invalid("unsupported selected constant cast")),
    }
}
