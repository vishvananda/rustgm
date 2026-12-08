//! The reserved names distinguish numeric conversion from bitwise half carriers.
use super::VectorWidth;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatCastKind {
    DoubleSingle,
    SingleDouble,
    DoubleHalf,
    HalfDouble,
    SingleHalf,
    HalfSingle,
    HalfBitsSingle,
    SingleHalfBits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatCast {
    pub kind: FloatCastKind,
    pub width: VectorWidth,
    pub scalar: bool,
    pub masked: bool,
}

impl FloatCast {
    pub(super) fn named(stem: &str) -> Option<Self> {
        use FloatCastKind::{
            DoubleHalf, DoubleSingle, HalfBitsSingle, HalfDouble, HalfSingle, SingleDouble,
            SingleHalf, SingleHalfBits,
        };
        use VectorWidth::{Xmm, Zmm};
        if let Some(mode) = stem.strip_prefix("vcvtps2ph.") {
            let width = VectorWidth::named(mode)?;
            return (width != Zmm).then_some(Self {
                kind: SingleHalfBits,
                width,
                scalar: false,
                masked: false,
            });
        }
        let (family, name) = stem.split_once(".mask.")?;
        if let Some(name) = name.strip_suffix(".round") {
            let kind = match (family, name) {
                ("avx512", "cvtsd2ss") => DoubleSingle,
                ("avx512", "cvtss2sd") => SingleDouble,
                ("avx512fp16", "vcvtsd2sh") => DoubleHalf,
                ("avx512fp16", "vcvtsh2sd") => HalfDouble,
                ("avx512fp16", "vcvtss2sh") => SingleHalf,
                ("avx512fp16", "vcvtsh2ss") => HalfSingle,
                _ => return None,
            };
            return Some(Self {
                kind,
                width: Xmm,
                scalar: true,
                masked: true,
            });
        }
        let legacy_double = name == "cvtpd2ps";
        let (name, width) = if legacy_double {
            (name, Xmm)
        } else {
            let (name, bits) = name.rsplit_once('.')?;
            (name, VectorWidth::named(bits)?)
        };
        let kind = match (family, name) {
            ("avx512", "cvtpd2ps") if legacy_double || width == Zmm => DoubleSingle,
            ("avx512", "cvtps2pd") if width == Zmm => SingleDouble,
            ("avx512", "vcvtph2ps") if width == Zmm => HalfBitsSingle,
            ("avx512", "vcvtps2ph") => SingleHalfBits,
            ("avx512fp16", "vcvtpd2ph") => DoubleHalf,
            ("avx512fp16", "vcvtph2pd") => HalfDouble,
            ("avx512fp16", "vcvtps2phx") => SingleHalf,
            ("avx512fp16", "vcvtph2psx") => HalfSingle,
            _ => return None,
        };
        Some(Self {
            kind,
            width,
            scalar: false,
            masked: true,
        })
    }
}
