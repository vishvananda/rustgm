use std::borrow::Cow;

use crate::lexer::{Kind, radix_prefix};

use super::{Literal, float, hex_digit};

macro_rules! suffixes {
    ($name:ident { $($variant:ident => $spelling:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(crate) enum $name { $($variant),+ }

        impl $name {
            fn parse(suffix: &str) -> Option<Self> {
                match suffix {
                    $($spelling => Some(Self::$variant),)+
                    _ => None,
                }
            }

            pub(crate) fn spelling(self) -> &'static str {
                match self {
                    $(Self::$variant => $spelling,)+
                }
            }
        }
    };
}

suffixes!(IntType {
    U8 => "u8", U16 => "u16", U32 => "u32", U64 => "u64", U128 => "u128", Usize => "usize",
    I8 => "i8", I16 => "i16", I32 => "i32", I64 => "i64", I128 => "i128", Isize => "isize",
});

impl IntType {
    pub(crate) fn width(self) -> u32 {
        match self {
            Self::U8 | Self::I8 => 8,
            Self::U16 | Self::I16 => 16,
            Self::U32 | Self::I32 => 32,
            Self::U64 | Self::I64 | Self::Usize | Self::Isize => 64,
            Self::U128 | Self::I128 => 128,
        }
    }

    pub(crate) fn is_signed(self) -> bool {
        matches!(
            self,
            Self::I8 | Self::I16 | Self::I32 | Self::I64 | Self::I128 | Self::Isize
        )
    }
}

#[derive(Clone)]
pub(crate) struct Integer {
    // Keep the exact magnitude without raising the alignment of every Literal.
    magnitude: [u8; 16],
    pub(crate) suffix: Option<IntType>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ConvertedInteger {
    pub(crate) bits: u128,
    pub(crate) overflow: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct UnsignedNegation;

impl Integer {
    pub(super) fn new(magnitude: u128, suffix: Option<IntType>) -> Self {
        Self {
            magnitude: magnitude.to_ne_bytes(),
            suffix,
        }
    }

    pub(crate) fn magnitude(&self) -> u128 {
        u128::from_ne_bytes(self.magnitude)
    }

    // Type agreement and the overflow lint belong to expression semantics.
    #[allow(dead_code)]
    pub(crate) fn convert(
        &self,
        target: IntType,
        negative: bool,
    ) -> Result<ConvertedInteger, UnsignedNegation> {
        let signed = target.is_signed();
        if negative && !signed {
            return Err(UnsignedNegation);
        }
        let mask = u128::MAX >> (128 - target.width());
        let limit = match (signed, negative) {
            (_, true) => (mask >> 1) + 1,
            (true, false) => mask >> 1,
            (false, false) => mask,
        };
        let magnitude = self.magnitude();
        let bits = if negative {
            magnitude.wrapping_neg()
        } else {
            magnitude
        };
        Ok(ConvertedInteger {
            bits: bits & mask,
            overflow: magnitude > limit,
        })
    }
}

suffixes!(FloatType { F16 => "f16", F32 => "f32", F64 => "f64", F128 => "f128" });

impl FloatType {
    pub(crate) fn hex_digits(self) -> usize {
        match self {
            Self::F16 => 4,
            Self::F32 => 8,
            Self::F64 => 16,
            Self::F128 => 32,
        }
    }
}

pub(crate) struct Decimal<'source>(pub(super) Cow<'source, str>);

impl Decimal<'_> {
    pub(crate) fn spelling(&self) -> &str {
        &self.0
    }

    pub(crate) fn to_bits(&self, target: FloatType) -> u128 {
        let spelling = self.spelling();
        match target {
            FloatType::F16 => float::to_bits(spelling, 10, 15),
            FloatType::F32 => spelling
                .parse::<f32>()
                .expect("validated decimal")
                .to_bits()
                .into(),
            FloatType::F64 => spelling
                .parse::<f64>()
                .expect("validated decimal")
                .to_bits()
                .into(),
            FloatType::F128 => float::to_bits(spelling, 112, 16383),
        }
    }
}

pub(super) fn decode<'source>(
    kind: Kind,
    body: &'source str,
    suffix: &str,
    pool: Option<&'source mut Vec<u8>>,
) -> Result<Literal<'source>, &'static str> {
    let radix = radix_prefix(body.as_bytes());
    let float_suffix = FloatType::parse(suffix);
    if let Some(radix) = radix {
        if kind == Kind::Float {
            // PA1 groups both period and exponent continuations with the number.
            return Err(if body.contains('.') {
                "non-decimal floating literal is not supported"
            } else {
                "invalid integer suffix"
            });
        }
        return integer(&body[2..], radix, suffix, float_suffix);
    }

    if kind == Kind::Float || float_suffix.is_some() {
        let trimmed = body.trim_end_matches('_');
        if trimmed.ends_with(['e', 'E', '+', '-']) {
            return Err("floating exponent has no digits");
        }
        if !suffix.is_empty() && float_suffix.is_none() {
            return Err("invalid floating suffix");
        }
        let spelling = if let Some(first) = trimmed.find('_') {
            let tail = trimmed.as_bytes()[first + 1..]
                .iter()
                .copied()
                .filter(|byte| *byte != b'_');
            match pool {
                Some(pool) => {
                    let start = pool.len();
                    pool.extend_from_slice(&trimmed.as_bytes()[..first]);
                    pool.extend(tail);
                    Cow::Borrowed(std::str::from_utf8(&pool[start..]).unwrap())
                }
                None => {
                    let mut spelling = String::with_capacity((trimmed.len() - 1).min(256));
                    spelling.push_str(&trimmed[..first]);
                    spelling.extend(tail.map(char::from));
                    Cow::Owned(spelling)
                }
            }
        } else {
            Cow::Borrowed(trimmed)
        };
        return Ok(Literal::Float {
            decimal: Decimal(spelling),
            suffix: float_suffix,
        });
    }

    integer(body, 10, suffix, None)
}

fn integer<'source>(
    digits: &'source str,
    radix: u8,
    suffix: &str,
    float_suffix: Option<FloatType>,
) -> Result<Literal<'source>, &'static str> {
    let mut magnitude = 0u128;
    let mut has_digit = false;
    for byte in digits.bytes() {
        if byte == b'_' {
            continue;
        }
        let digit = hex_digit(byte)
            .filter(|&digit| digit < radix)
            .ok_or("digit outside literal radix")?;
        has_digit = true;
        magnitude = magnitude
            .checked_mul(radix.into())
            .and_then(|value| value.checked_add(digit.into()))
            .ok_or("integer magnitude exceeds u128")?;
    }
    if !has_digit {
        return Err("numeric literal has no digits");
    }
    if float_suffix.is_some() {
        return Err("non-decimal floating literal is not supported");
    }
    let suffix = if suffix.is_empty() {
        None
    } else {
        Some(IntType::parse(suffix).ok_or("invalid integer suffix")?)
    };
    Ok(Literal::Integer(Integer::new(magnitude, suffix)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_target_bits_and_reports_overflow() {
        use IntType::*;
        for (target, magnitude, negative, bits, overflow) in [
            (I8, 128, false, 128, true),
            (I8, 128, true, 128, false),
            (I8, 129, true, 127, true),
            (I8, 1, true, 255, false),
            (I128, 1 << 127, true, 1 << 127, false),
            (I128, 1 << 127, false, 1 << 127, true),
            (Isize, 1 << 63, true, 1 << 63, false),
            (U8, 256, false, 0, true),
            (Usize, 1 << 64, false, 0, true),
            (U128, u128::MAX, false, u128::MAX, false),
        ] {
            let literal = Integer::new(magnitude, None);
            assert_eq!(
                literal.convert(target, negative),
                Ok(ConvertedInteger { bits, overflow })
            );
        }
        let zero = Integer::new(0, None);
        assert_eq!(zero.convert(U8, true), Err(UnsignedNegation));
    }
}
