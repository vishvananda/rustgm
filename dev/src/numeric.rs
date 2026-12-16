//! Target scalar kinds and arithmetic, independent of literal decoding.
pub(crate) mod float;

#[expect(
    clippy::cast_possible_truncation,
    reason = "extract the low limb of a 128-bit product or bit pattern"
)]
pub(crate) fn low_word(value: u128) -> u64 {
    value as u64
}

macro_rules! suffixes {
    ($name:ident { $($variant:ident => $spelling:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(crate) enum $name { $($variant),+ }

        impl $name {
            pub(crate) fn parse(suffix: &str) -> Option<Self> {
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
