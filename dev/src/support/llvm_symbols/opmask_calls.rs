//! AVX-512 integer mask operations retain exactly one selected width.
use super::VectorWidth;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegerMaskKind {
    ShuffleBit,
    Intersect { quadword: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntegerMask {
    pub width: VectorWidth,
    pub kind: IntegerMaskKind,
}

impl IntegerMask {
    pub(super) fn named(stem: &str) -> Option<Self> {
        let (name, size) = stem.strip_prefix("avx512.")?.rsplit_once('.')?;
        let width = VectorWidth::named(size)?;
        let kind = match name {
            "vpshufbitqmb" => IntegerMaskKind::ShuffleBit,
            "vp2intersect.d" => IntegerMaskKind::Intersect { quadword: false },
            "vp2intersect.q" => IntegerMaskKind::Intersect { quadword: true },
            _ => return None,
        };
        Some(Self { width, kind })
    }
}
