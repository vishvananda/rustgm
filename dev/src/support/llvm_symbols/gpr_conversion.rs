//! Actual float/GPR conversions have a vector carrier and an exact integer width.
use super::FloatLane;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GprConversionKind {
    ToInteger { truncate: bool },
    FromInteger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GprConversion {
    pub lane: FloatLane,
    pub kind: GprConversionKind,
    pub wide: bool,
    pub unsigned: bool,
}

impl GprConversion {
    pub(super) fn named(stem: &str) -> Option<Self> {
        use FloatLane::{Double, Half, Single};
        let (family, name) = stem.split_once('.')?;
        let (lane, wide, unsigned) = match (family, name) {
            ("avx512", "cvtsi2sd64") => (Double, true, false),
            ("avx512", "cvtusi642sd") => (Double, true, true),
            ("avx512", "cvtsi2ss32") => (Single, false, false),
            ("avx512", "cvtusi2ss") => (Single, false, true),
            ("avx512", "cvtsi2ss64") => (Single, true, false),
            ("avx512", "cvtusi642ss") => (Single, true, true),
            ("avx512fp16", "vcvtsi2sh") => (Half, false, false),
            ("avx512fp16", "vcvtusi2sh") => (Half, false, true),
            ("avx512fp16", "vcvtsi642sh") => (Half, true, false),
            ("avx512fp16", "vcvtusi642sh") => (Half, true, true),
            _ => return Self::to_integer(family, name),
        };
        Some(Self {
            lane,
            wide,
            unsigned,
            kind: GprConversionKind::FromInteger,
        })
    }

    fn to_integer(family: &str, name: &str) -> Option<Self> {
        use FloatLane::{Double, Half, Single};
        let (stem, truncate, short_default) = match family {
            "avx512" if name.starts_with("cvtt") => (name.strip_prefix("cvtt")?, true, true),
            "avx512" => (name.strip_prefix("vcvt")?, false, false),
            "avx512fp16" if name.starts_with("vcvtt") => (name.strip_prefix("vcvtt")?, true, false),
            "avx512fp16" => (name.strip_prefix("vcvt")?, false, false),
            _ => return None,
        };
        let (lane, result) = stem.split_once('2')?;
        let lane = match (family, lane) {
            ("avx512", "ss") => Single,
            ("avx512", "sd") => Double,
            ("avx512fp16", "sh") => Half,
            _ => return None,
        };
        let (result, unsigned) = result
            .strip_prefix('u')
            .map_or((result, false), |bits| (bits, true));
        let wide = match result {
            "si" if short_default => false,
            "si32" if !short_default => false,
            "si64" => true,
            _ => return None,
        };
        Some(Self {
            lane,
            kind: GprConversionKind::ToInteger { truncate },
            wide,
            unsigned,
        })
    }
}
