//! The selected floating lane operation and its constant value rules.
use crate::{literal::value::FloatBits, sema::model::Scalar};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FloatLaneMath {
    Ceil,
    Floor,
    Round,
    RoundTiesEven,
    Trunc,
    Sqrt,
    Sin,
    Cos,
    Exp,
    Exp2,
    Ln,
    Log2,
    Log10,
    Fma,
    NumberExtremum { minimum: bool },
}

impl FloatLaneMath {
    pub(crate) const fn arity(self) -> usize {
        match self {
            Self::Fma => 3,
            Self::NumberExtremum { .. } => 2,
            _ => 1,
        }
    }

    pub(super) const fn const_executable(self) -> bool {
        matches!(
            self,
            Self::Ceil
                | Self::Floor
                | Self::Round
                | Self::RoundTiesEven
                | Self::Trunc
                | Self::Fma
                | Self::NumberExtremum { .. }
        )
    }

    pub(crate) fn evaluate(self, operands: [Scalar; 3]) -> Result<Scalar, &'static str> {
        macro_rules! apply {
            ($precision:ty, $a:ident, $b:ident, $c:ident) => {{
                let a = <$precision>::from_bits($a);
                let result = match self {
                    FloatLaneMath::Ceil => a.ceil(),
                    FloatLaneMath::Floor => a.floor(),
                    FloatLaneMath::Round => a.round(),
                    FloatLaneMath::RoundTiesEven => a.round_ties_even(),
                    FloatLaneMath::Trunc => a.trunc(),
                    FloatLaneMath::Fma => {
                        a.mul_add(<$precision>::from_bits($b), <$precision>::from_bits($c))
                    }
                    FloatLaneMath::NumberExtremum { minimum } => {
                        let b = <$precision>::from_bits($b);
                        if b.is_nan() || (if minimum { a < b } else { a > b }) {
                            a
                        } else {
                            b
                        }
                    }
                    _ => return Err("SIMD float operation is runtime-only"),
                };
                result.to_bits()
            }};
        }
        Ok(Scalar::Float(match operands {
            [
                Scalar::Float(FloatBits::F32(a)),
                Scalar::Float(FloatBits::F32(b)),
                Scalar::Float(FloatBits::F32(c)),
            ] => FloatBits::F32(apply!(f32, a, b, c)),
            [
                Scalar::Float(FloatBits::F64(a)),
                Scalar::Float(FloatBits::F64(b)),
                Scalar::Float(FloatBits::F64(c)),
            ] => FloatBits::F64(apply!(f64, a, b, c)),
            _ => return Err("constant SIMD float operation requires f32 or f64 lanes"),
        }))
    }
}
