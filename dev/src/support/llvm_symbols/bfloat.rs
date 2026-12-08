//! The original BF16 declarations carry their packed words as signed i16 lanes.
use super::VectorWidth;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bfloat {
    pub width: VectorWidth,
    pub kind: BfloatKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BfloatKind {
    ConvertPair,
    ConvertSingle,
    Dot,
}

impl Bfloat {
    pub(super) fn named(stem: &str) -> Option<Self> {
        let (kind, size) = stem.strip_prefix("avx512bf16.")?.rsplit_once('.')?;
        let width = VectorWidth::named(size)?;
        let kind = match kind {
            "cvtne2ps2bf16" => BfloatKind::ConvertPair,
            "dpbf16ps" => BfloatKind::Dot,
            "mask.cvtneps2bf16" if width == VectorWidth::Xmm => BfloatKind::ConvertSingle,
            "cvtneps2bf16" if width != VectorWidth::Xmm => BfloatKind::ConvertSingle,
            _ => return None,
        };
        Some(Self { width, kind })
    }
}
