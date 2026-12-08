//! Exact x86 declarations for unpredicated EVEX integer and shuffle families.
use super::{PackedLane, Shift, VectorWidth};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvexIntegerOp {
    Conflict(PackedLane),
    Shift(Shift, PackedLane),
    Permute(PackedLane),
    PermuteInHalves(PackedLane),
    MultiplyAddWords,
    MultiplyAddBytes,
    RoundedMultiply,
    SumAbsoluteDifferences,
    ByteShuffle,
    MultiShift,
    SlidingDifference,
    MultiplyAdd52 { high: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvexInteger {
    pub op: EvexIntegerOp,
    pub width: VectorWidth,
}

impl EvexInteger {
    pub(super) fn named(stem: &str) -> Option<Self> {
        use EvexIntegerOp::{
            ByteShuffle, Conflict, MultiShift, MultiplyAdd52, MultiplyAddBytes, MultiplyAddWords,
            PermuteInHalves, RoundedMultiply, SlidingDifference, SumAbsoluteDifferences,
        };
        use PackedLane::{Double, Doubleword, Quadword, Single};
        let (name, width) = stem.rsplit_once('.')?;
        let width = VectorWidth::named(width)?;
        let wide = width == VectorWidth::Zmm;
        let op = match name {
            "conflict.d" => Conflict(Doubleword),
            "conflict.q" => Conflict(Quadword),
            "pmaddw.d" if wide => MultiplyAddWords,
            "pmaddubs.w" if wide => MultiplyAddBytes,
            "pmul.hr.sw" if wide => RoundedMultiply,
            "psad.bw" if wide => SumAbsoluteDifferences,
            "pshuf.b" if wide => ByteShuffle,
            "vpermilvar.ps" if wide => PermuteInHalves(Single),
            "vpermilvar.pd" if wide => PermuteInHalves(Double),
            "pmultishift.qb" => MultiShift,
            "dbpsadbw" => SlidingDifference,
            "vpmadd52l.uq" => MultiplyAdd52 { high: false },
            "vpmadd52h.uq" => MultiplyAdd52 { high: true },
            _ => Self::permute(name, width).or_else(|| Self::shift(name, wide))?,
        };
        Some(Self { op, width })
    }

    fn permute(name: &str, width: VectorWidth) -> Option<EvexIntegerOp> {
        use PackedLane::{Byte, Double, Doubleword, Quadword, Single, Word};
        let lane = match name.strip_prefix("permvar.")? {
            "qi" => Byte,
            "hi" => Word,
            "si" if width == VectorWidth::Zmm => Doubleword,
            "sf" if width == VectorWidth::Zmm => Single,
            "di" if width != VectorWidth::Xmm => Quadword,
            "df" if width != VectorWidth::Xmm => Double,
            _ => return None,
        };
        Some(EvexIntegerOp::Permute(lane))
    }

    fn shift(name: &str, wide: bool) -> Option<EvexIntegerOp> {
        let (operation, lane) = name.split_once('.')?;
        let operation = match operation {
            "psll" => Shift::Left,
            "psrl" => Shift::LogicalRight,
            "psra" => Shift::ArithmeticRight,
            _ => return None,
        };
        let lane = match lane {
            "w" if wide => PackedLane::Word,
            "d" if wide => PackedLane::Doubleword,
            "q" if wide || operation == Shift::ArithmeticRight => PackedLane::Quadword,
            _ => return None,
        };
        Some(EvexIntegerOp::Shift(operation, lane))
    }
}
