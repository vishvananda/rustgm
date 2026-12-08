//! Reserved LLVM names retain typed operation identity instead of C linkage fallback.
use super::{
    hash::HashMap,
    linkage::SymbolNameId,
    retained::{self, Growth},
};

mod bfloat;
mod evex_integer;
mod fixup_control;
mod gpr_conversion;
mod opmask_calls;
mod precision_cast;
pub use bfloat::{Bfloat, BfloatKind};
pub use evex_integer::{EvexInteger, EvexIntegerOp};
pub use fixup_control::FloatFixup;
pub use gpr_conversion::{GprConversion, GprConversionKind};
pub use opmask_calls::{IntegerMask, IntegerMaskKind};
pub use precision_cast::{FloatCast, FloatCastKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Population,
    ReverseBits,
    SwapBytes,
    X86Control(X86Control),
    X86State(X86State),
    Avx2Gather(Gather),
    Avx512IndexedMemory(IndexedMemory),
    UnalignedIntegerLoad {
        wide: bool,
    },
    Crc32(InputWidth),
    StringCompare(PackedStrings),
    Sse2MaskedStore,
    CachePrefetch,
    ReadXcr,
    ProcessorRead(ProcessorRead),
    BitManipulation {
        instruction: BitManipulation,
        wide: bool,
    },
    Carry {
        subtract: bool,
        wide: bool,
    },
    PackedCrypto(PackedCrypto),
    Galois(Galois, VectorWidth),
    HashRounds(HashRounds),
    TwoTablePermute(TwoTablePermute),
    MaskedCompaction(MaskedCompaction),
    MaskedNarrowing(MaskedNarrowing),
    DotProduct(DotProduct),
    Bfloat(Bfloat),
    TernaryLogic {
        quadword: bool,
        width: VectorWidth,
    },
    FloatingCompare(FloatingLanes),
    VectorMask(VectorMask),
    ScalarMaskCompare(MaskLanes),
    IntegerMask(IntegerMask),
    IntegerFloat(IntegerFloat),
    FloatInteger(FloatInteger),
    GprConversion(GprConversion),
    FloatTransform(FloatTransform),
    FloatFixup(FloatFixup),
    FloatCast(FloatCast),
    RoundedMath(RoundedMath),
    FusedMath(FusedMath),
    ComplexHalf(ComplexHalf),
    ScalarCompare(ScalarCompare),
    ScalarConversion(ScalarConversion),
    PackedFloatToInteger {
        lanes: FloatingLanes,
        truncate: bool,
    },
    FloatingApproximation {
        lanes: FloatingLanes,
        square_root: bool,
    },
    FloatingExtremum {
        lanes: FloatingLanes,
        maximum: bool,
    },
    FloatingImmediate {
        lanes: FloatingLanes,
        kind: FloatingImmediate,
    },
    MinimumWordPosition,
    PackedTest {
        wide: bool,
    },
    FloatingTest {
        lanes: FloatingLanes,
        condition: FloatingTest,
    },
    EvexInteger(EvexInteger),
    PackedInteger(PackedInteger),
    PackedShuffle(PackedShuffle),
    PackedShift(PackedShift),
    SlidingSad {
        wide: bool,
    },
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputWidth {
    Byte,
    Word,
    Doubleword,
    Quadword,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntropyWidth {
    Word,
    Doubleword,
    Quadword,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessorRead {
    Entropy { seed: bool, width: EntropyWidth },
    Timestamp { auxiliary: bool },
}

impl ProcessorRead {
    fn named(name: &str) -> Option<Self> {
        match name {
            "rdtsc" => return Some(Self::Timestamp { auxiliary: false }),
            "rdtscp" => return Some(Self::Timestamp { auxiliary: true }),
            _ => {}
        }
        let (name, width) = name.split_once('.')?;
        let seed = match name {
            "rdrand" => false,
            "rdseed" => true,
            _ => return None,
        };
        let width = match width {
            "16" => EntropyWidth::Word,
            "32" => EntropyWidth::Doubleword,
            "64" => EntropyWidth::Quadword,
            _ => return None,
        };
        Some(Self::Entropy { seed, width })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitManipulation {
    ExtractRange,
    ZeroHigh,
    Deposit,
    ExtractMasked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VectorWidth {
    Xmm,
    Ymm,
    Zmm,
}

impl VectorWidth {
    fn named(width: &str) -> Option<Self> {
        match width {
            "128" => Some(Self::Xmm),
            "256" => Some(Self::Ymm),
            "512" => Some(Self::Zmm),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackedLane {
    Byte,
    Word,
    Doubleword,
    Quadword,
    Single,
    Double,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DotProductLanes {
    SignedBytes,
    SignedUnsignedBytes,
    UnsignedSignedBytes,
    UnsignedBytes,
    SignedWords,
    SignedUnsignedWords,
    UnsignedSignedWords,
    UnsignedWords,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DotProduct {
    pub lanes: DotProductLanes,
    pub saturating: bool,
    pub width: VectorWidth,
}

impl DotProduct {
    fn named(name: &str) -> Option<Self> {
        let (family, form) = name.split_once('.')?;
        let (instruction, width) = form.strip_prefix("vpdp")?.split_once('.')?;
        let (instruction, saturating) = instruction
            .strip_suffix('s')
            .map_or((instruction, false), |operation| (operation, true));
        let width = VectorWidth::named(width)?;
        let lanes = match (family, instruction) {
            ("avx512", "busd") => DotProductLanes::UnsignedSignedBytes,
            ("avx512", "wssd") => DotProductLanes::SignedWords,
            ("avx2", form) if width != VectorWidth::Zmm => match form {
                "bssd" => DotProductLanes::SignedBytes,
                "bsud" => DotProductLanes::SignedUnsignedBytes,
                "buud" => DotProductLanes::UnsignedBytes,
                "wsud" => DotProductLanes::SignedUnsignedWords,
                "wusd" => DotProductLanes::UnsignedSignedWords,
                "wuud" => DotProductLanes::UnsignedWords,
                _ => return None,
            },
            _ => return None,
        };
        Some(Self {
            lanes,
            saturating,
            width,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TwoTablePermute {
    pub lane: PackedLane,
    pub width: VectorWidth,
}

impl TwoTablePermute {
    fn named(name: &str) -> Option<Self> {
        let (lane, width) = name.strip_prefix("avx512.vpermi2var.")?.split_once('.')?;
        Some(Self {
            lane: match lane {
                "qi" => PackedLane::Byte,
                "hi" => PackedLane::Word,
                "d" => PackedLane::Doubleword,
                "q" => PackedLane::Quadword,
                "ps" => PackedLane::Single,
                "pd" => PackedLane::Double,
                _ => return None,
            },
            width: VectorWidth::named(width)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compaction {
    Compress,
    CompressStore,
    Expand,
    ExpandLoad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Narrowing {
    Truncate,
    SignedSaturate,
    UnsignedSaturate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NarrowingLanes {
    WordByte,
    DoublewordByte,
    QuadwordByte,
    DoublewordWord,
    QuadwordWord,
    QuadwordDoubleword,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaskedNarrowing {
    pub kind: Narrowing,
    pub lanes: NarrowingLanes,
    pub width: VectorWidth,
    pub store: bool,
}

impl MaskedNarrowing {
    fn named(name: &str) -> Option<Self> {
        let (operation, shape) = name.strip_prefix("avx512.mask.")?.split_once('.')?;
        let kind = match operation {
            "pmov" => Narrowing::Truncate,
            "pmovs" => Narrowing::SignedSaturate,
            "pmovus" => Narrowing::UnsignedSaturate,
            _ => return None,
        };
        let (lanes, width) = shape.split_once('.')?;
        let lanes = match lanes {
            "wb" => NarrowingLanes::WordByte,
            "db" => NarrowingLanes::DoublewordByte,
            "qb" => NarrowingLanes::QuadwordByte,
            "dw" => NarrowingLanes::DoublewordWord,
            "qw" => NarrowingLanes::QuadwordWord,
            "qd" => NarrowingLanes::QuadwordDoubleword,
            _ => return None,
        };
        let memory_width = width.strip_prefix("mem.");
        Some(Self {
            kind,
            lanes,
            width: VectorWidth::named(memory_width.unwrap_or(width))?,
            store: memory_width.is_some(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaskedCompaction {
    pub kind: Compaction,
    pub lane: PackedLane,
    pub width: VectorWidth,
}

impl MaskedCompaction {
    fn named(name: &str) -> Option<Self> {
        let (kind, form) = name.strip_prefix("avx512.mask.")?.split_once('.')?;
        let (kind, lanes) = match kind {
            "compress" => form
                .strip_prefix("store.")
                .map_or((Compaction::Compress, form), |rest| {
                    (Compaction::CompressStore, rest)
                }),
            "expand" => form
                .strip_prefix("load.")
                .map_or((Compaction::Expand, form), |rest| {
                    (Compaction::ExpandLoad, rest)
                }),
            _ => return None,
        };
        let (lane, width) = lanes.split_once('.')?;
        let lane = match lane {
            "b" => PackedLane::Byte,
            "w" => PackedLane::Word,
            "d" => PackedLane::Doubleword,
            "q" => PackedLane::Quadword,
            "ps" => PackedLane::Single,
            "pd" => PackedLane::Double,
            _ => return None,
        };
        Some(Self {
            kind,
            lane,
            width: VectorWidth::named(width)?,
        })
    }
}

fn packed_ternary_logic(name: &str) -> Option<Operation> {
    let (lane, width) = name.strip_prefix("avx512.pternlog.")?.split_once('.')?;
    let quadword = match lane {
        "d" => false,
        "q" => true,
        _ => return None,
    };
    Some(Operation::TernaryLogic {
        quadword,
        width: VectorWidth::named(width)?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AesRound {
    Encrypt,
    EncryptLast,
    Decrypt,
    DecryptLast,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackedCrypto {
    Round(AesRound, VectorWidth),
    InverseMix,
    KeyAssist,
    CarrylessMultiply(VectorWidth),
}

/// Operations on independent byte lanes in the x86 GF(2^8) field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Galois {
    Multiply,
    Affine,
    InverseAffine,
}

impl Galois {
    fn named(name: &str) -> Option<Operation> {
        let (stem, width) = name.rsplit_once('.')?;
        let operation = match stem {
            "vgf2p8mulb" => Self::Multiply,
            "vgf2p8affineqb" => Self::Affine,
            "vgf2p8affineinvqb" => Self::InverseAffine,
            _ => return None,
        };
        Some(Operation::Galois(operation, VectorWidth::named(width)?))
    }
}

/// Fixed 128-bit SHA-1 and SHA-256 operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashRounds {
    Sha1Message1,
    Sha1Message2,
    Sha1NextE,
    Sha1Rounds4,
    Sha256Message1,
    Sha256Message2,
    Sha256Rounds2,
}

impl HashRounds {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "sha1msg1" => Self::Sha1Message1,
            "sha1msg2" => Self::Sha1Message2,
            "sha1nexte" => Self::Sha1NextE,
            "sha1rnds4" => Self::Sha1Rounds4,
            "sha256msg1" => Self::Sha256Message1,
            "sha256msg2" => Self::Sha256Message2,
            "sha256rnds2" => Self::Sha256Rounds2,
            _ => return None,
        })
    }
}

/// Mask-producing x86 FP comparisons and classifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VectorMask {
    pub lanes: MaskLanes,
    pub width: VectorWidth,
    pub scalar: bool,
    pub class: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskLanes {
    Half,
    Single,
    Double,
}

impl VectorMask {
    fn named(stem: &str) -> Option<Self> {
        let (family, stem) = stem.split_once('.')?;
        let half = match family {
            "avx512" => false,
            "avx512fp16" => true,
            _ => return None,
        };
        let (name, class) = if let Some(name) = stem.strip_prefix("mask.cmp.") {
            (name, false)
        } else if let Some(name) = stem.strip_prefix("mask.fpclass.") {
            (name, true)
        } else {
            (stem.strip_prefix("fpclass.")?, true)
        };
        let (kind, width, scalar) = name.split_once('.').map_or_else(
            || Some((name, VectorWidth::Xmm, true)),
            |(kind, width)| Some((kind, VectorWidth::named(width)?, false)),
        )?;
        let lanes = match (kind, scalar, half) {
            ("ph", false, true) | ("sh", true, true) => MaskLanes::Half,
            ("ps", false, false) | ("ss", true, false) => MaskLanes::Single,
            ("pd", false, false) | ("sd", true, false) => MaskLanes::Double,
            _ => return None,
        };
        if class && !stem.starts_with(if scalar { "mask.fpclass." } else { "fpclass." }) {
            return None;
        }
        Some(Self {
            lanes,
            width,
            scalar,
            class,
        })
    }

    pub(crate) const fn suppresses_exceptions(self) -> bool {
        !self.class && (self.scalar || matches!(self.width, VectorWidth::Zmm))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntegerFloat {
    pub lanes: IntegerFloatLanes,
    pub source: VectorWidth,
    pub unsigned: bool,
    pub masked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegerFloatLanes {
    WordHalf,
    DoublewordHalf,
    QuadwordHalf,
    DoublewordSingle,
    QuadwordSingle,
    QuadwordDouble,
}

impl IntegerFloat {
    fn named(stem: &str) -> Option<Self> {
        use IntegerFloatLanes::{
            DoublewordHalf, DoublewordSingle, QuadwordDouble, QuadwordHalf, QuadwordSingle,
            WordHalf,
        };
        use VectorWidth::{Xmm, Ymm, Zmm};

        if let Some(masked) = Self::masked(stem) {
            return Some(masked);
        }
        let stem = stem.strip_prefix("avx512.")?;
        let (source, shape) = stem.split_once(".round.")?;
        let unsigned = match source {
            "sitofp" => false,
            "uitofp" => true,
            _ => return None,
        };
        let (lanes, source) = match shape {
            "v8f16.v8i16" => (WordHalf, Xmm),
            "v16f16.v16i16" => (WordHalf, Ymm),
            "v32f16.v32i16" => (WordHalf, Zmm),
            "v8f16.v8i32" => (DoublewordHalf, Ymm),
            "v16f16.v16i32" => (DoublewordHalf, Zmm),
            "v8f16.v8i64" => (QuadwordHalf, Zmm),
            "v16f32.v16i32" => (DoublewordSingle, Zmm),
            "v4f32.v4i64" => (QuadwordSingle, Ymm),
            "v8f32.v8i64" => (QuadwordSingle, Zmm),
            "v2f64.v2i64" => (QuadwordDouble, Xmm),
            "v4f64.v4i64" => (QuadwordDouble, Ymm),
            "v8f64.v8i64" => (QuadwordDouble, Zmm),
            _ => return None,
        };
        Some(Self {
            lanes,
            source,
            unsigned,
            masked: false,
        })
    }

    fn masked(stem: &str) -> Option<Self> {
        use IntegerFloatLanes::{DoublewordHalf, QuadwordHalf, QuadwordSingle};
        let (stem, half) = match stem.strip_prefix("avx512fp16.mask.") {
            Some(half) => (half, true),
            None => (stem.strip_prefix("avx512.mask.")?, false),
        };
        let (instruction, width) = stem.split_once('.')?;
        let (lanes, unsigned) = match (half, instruction) {
            (true, "vcvtdq2ph") => (DoublewordHalf, false),
            (true, "vcvtudq2ph") => (DoublewordHalf, true),
            (true, "vcvtqq2ph") => (QuadwordHalf, false),
            (true, "vcvtuqq2ph") => (QuadwordHalf, true),
            (false, "cvtqq2ps") => (QuadwordSingle, false),
            (false, "cvtuqq2ps") => (QuadwordSingle, true),
            _ => return None,
        };
        let source = match width {
            "128" => VectorWidth::Xmm,
            "256" if lanes == QuadwordHalf => VectorWidth::Ymm,
            _ => return None,
        };
        Some(Self {
            lanes,
            source,
            unsigned,
            masked: true,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatInteger {
    pub input: FloatLane,
    pub output: FloatIntegerOutput,
    pub width: VectorWidth,
    pub unsigned: bool,
    pub truncate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatLane {
    Half,
    Single,
    Double,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatIntegerOutput {
    Word,
    Doubleword,
    Quadword,
}

impl FloatInteger {
    fn named(stem: &str) -> Option<Self> {
        use FloatIntegerOutput::{Doubleword, Quadword, Word};
        use FloatLane::{Double, Half, Single};
        use VectorWidth::{Xmm, Ymm, Zmm};

        let (stem, half) = match stem.strip_prefix("avx512.mask.cvt") {
            Some(stem) => (stem, false),
            None => (stem.strip_prefix("avx512fp16.mask.vcvt")?, true),
        };
        let (stem, truncate) = stem.strip_prefix('t').map_or((stem, false), |s| (s, true));
        let (source, rest) = stem.split_once('2')?;
        let input = match (source, half) {
            ("ph", true) => Half,
            ("ps", false) => Single,
            ("pd", false) => Double,
            _ => return None,
        };
        let (destination, width) = rest.split_once('.')?;
        let width = match width {
            "128" => Xmm,
            "256" => Ymm,
            "512" => Zmm,
            _ => return None,
        };
        let (destination, unsigned) = destination
            .strip_prefix('u')
            .map_or((destination, false), |s| (s, true));
        let output = match (destination, input, width, unsigned) {
            ("w", Half, _, _) => Word,
            ("dq", Double, Ymm, false) | ("dq", Single, Xmm | Ymm, false) => return None,
            ("dq", _, _, _) => Doubleword,
            ("qq", _, _, _) => Quadword,
            _ => return None,
        };
        Some(Self {
            input,
            output,
            width,
            unsigned,
            truncate,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatTransform {
    pub operation: FloatTransformKind,
    pub lane: FloatLane,
    pub width: VectorWidth,
    pub scalar: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatTransformKind {
    Exponent,
    Mantissa,
    RoundScale,
    Reduce,
    Scale,
    Range,
    Reciprocal,
    ReciprocalRoot,
}

impl FloatTransform {
    fn named(stem: &str) -> Option<Self> {
        use FloatLane::{Double, Half, Single};
        use FloatTransformKind::{
            Exponent, Mantissa, Range, Reciprocal, ReciprocalRoot, Reduce, RoundScale, Scale,
        };
        use VectorWidth::{Xmm, Ymm, Zmm};
        let (suffix, half) = if let Some(suffix) = stem.strip_prefix("avx512fp16.") {
            (suffix, true)
        } else {
            (stem.strip_prefix("avx512.")?, false)
        };
        let (name, lanes) = suffix
            .strip_prefix("mask.")
            .unwrap_or(suffix)
            .split_once('.')?;
        let masked = suffix.starts_with("mask.");
        let operation = match (name, half, masked) {
            ("getexp", _, true) => Exponent,
            ("getmant", _, true) => Mantissa,
            ("rndscale", _, true) => RoundScale,
            ("reduce", _, true) => Reduce,
            ("scalef", _, true) => Scale,
            ("range", false, true) => Range,
            ("rcp14", false, false) | ("rcp", true, true) => Reciprocal,
            ("rsqrt14", false, false) | ("rsqrt", true, true) => ReciprocalRoot,
            _ => return None,
        };
        let suffix = match lanes.split_once('.') {
            Some((lane, "128")) => (lane, Xmm, false),
            Some((lane, "256")) => (lane, Ymm, false),
            Some((lane, "512")) => (lane, Zmm, false),
            None => (lanes, Xmm, true),
            _ => return None,
        };
        let (lane, width, scalar) = match (suffix, half) {
            (("ph", width, false), true) => (Half, width, false),
            (("ps", width, false), false) => (Single, width, false),
            (("pd", width, false), false) => (Double, width, false),
            (("sh", _, true), true) => (Half, Xmm, true),
            (("ss", _, true), false) => (Single, Xmm, true),
            (("sd", _, true), false) => (Double, Xmm, true),
            _ => return None,
        };
        Some(Self {
            operation,
            lane,
            width,
            scalar,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoundedMath {
    pub operator: RoundedMathKind,
    pub lane: FloatLane,
    pub width: VectorWidth,
    pub scalar: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoundedMathKind {
    Add,
    Subtract,
    Multiply,
    Divide,
    SquareRoot,
    Minimum,
    Maximum,
}

impl RoundedMath {
    fn named(stem: &str) -> Option<Self> {
        use FloatLane::{Double, Half, Single};
        use RoundedMathKind::{Add, Divide, Maximum, Minimum, Multiply, SquareRoot, Subtract};
        use VectorWidth::{Xmm, Ymm, Zmm};
        let (suffix, half) = if let Some(suffix) = stem.strip_prefix("avx512fp16.") {
            (suffix, true)
        } else {
            (stem.strip_prefix("avx512.")?, false)
        };
        let masked = suffix.strip_prefix("mask.");
        let (operator, format) = masked.unwrap_or(suffix).split_once('.')?;
        let operator = match operator {
            "add" => Add,
            "sub" => Subtract,
            "mul" => Multiply,
            "div" => Divide,
            "sqrt" => SquareRoot,
            "min" => Minimum,
            "max" => Maximum,
            _ => return None,
        };
        let packed = match (half, format) {
            (false, "ps.512") => Some((Single, Zmm)),
            (false, "pd.512") => Some((Double, Zmm)),
            (true, "ph.512") => Some((Half, Zmm)),
            (true, "ph.128") if matches!(operator, Minimum | Maximum) => Some((Half, Xmm)),
            (true, "ph.256") if matches!(operator, Minimum | Maximum) => Some((Half, Ymm)),
            _ => None,
        };
        let scalar = masked.is_some();
        let (lane, width) = if scalar {
            let lane = if operator == SquareRoot {
                format
            } else {
                format.strip_suffix(".round")?
            };
            (
                match (half, lane) {
                    (false, "ss") => Single,
                    (false, "sd") => Double,
                    (true, "sh") => Half,
                    _ => return None,
                },
                Xmm,
            )
        } else {
            packed?
        };
        Some(Self {
            operator,
            lane,
            width,
            scalar,
        })
    }

    pub(crate) const fn sae(self) -> bool {
        matches!(
            self.operator,
            RoundedMathKind::Minimum | RoundedMathKind::Maximum
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FusedMath {
    pub lane: FloatLane,
    pub scalar: bool,
    pub alternating: bool,
}

impl FusedMath {
    fn named(stem: &str) -> Option<Self> {
        let (suffix, half) = if let Some(suffix) = stem.strip_prefix("avx512fp16.") {
            (suffix, true)
        } else {
            (stem.strip_prefix("avx512.")?, false)
        };
        let (name, lane) = suffix.split_once('.')?;
        let (lane, scalar) = match (half, lane) {
            (true, "f16") => (FloatLane::Half, true),
            (false, "f32") => (FloatLane::Single, true),
            (false, "f64") => (FloatLane::Double, true),
            (true, "ph.512") => (FloatLane::Half, false),
            (false, "ps.512") => (FloatLane::Single, false),
            (false, "pd.512") => (FloatLane::Double, false),
            _ => return None,
        };
        let alternating = match name {
            "vfmadd" => false,
            "vfmaddsub" if !scalar => true,
            _ => return None,
        };
        Some(Self {
            lane,
            scalar,
            alternating,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComplexHalf {
    pub width: VectorWidth,
    pub scalar: bool,
    pub kind: ComplexHalfKind,
    pub zero: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComplexHalfKind {
    Multiply,
    ConjugateMultiply,
    Accumulate,
    ConjugateAccumulate,
}

impl ComplexHalf {
    fn named(stem: &str) -> Option<Self> {
        use VectorWidth::{Xmm, Ymm, Zmm};
        let (mask, word) = stem.strip_prefix("avx512fp16.")?.split_once('.')?;
        let zero = match mask {
            "mask" => false,
            "maskz" => true,
            _ => return None,
        };
        let (operation, width) = word.split_once('.')?;
        let kind = match operation {
            "vfmul" if !zero => ComplexHalfKind::Multiply,
            "vfcmul" if !zero => ComplexHalfKind::ConjugateMultiply,
            "vfmadd" => ComplexHalfKind::Accumulate,
            "vfcmadd" => ComplexHalfKind::ConjugateAccumulate,
            _ => return None,
        };
        let (width, scalar) = match width {
            "cph.128" => (Xmm, false),
            "cph.256" => (Ymm, false),
            "cph.512" => (Zmm, false),
            "csh" => (Xmm, true),
            _ => return None,
        };
        Some(Self {
            width,
            scalar,
            kind,
            zero,
        })
    }
}

impl PackedCrypto {
    fn named(name: &str) -> Option<Self> {
        use AesRound::{Decrypt, DecryptLast, Encrypt, EncryptLast};
        use VectorWidth::{Xmm, Ymm, Zmm};

        let (name, width) = match name.rsplit_once('.') {
            Some((name, "256")) => (name, Ymm),
            Some((name, "512")) => (name, Zmm),
            _ => (name, Xmm),
        };
        Some(match name {
            "aesni.aesenc" => Self::Round(Encrypt, width),
            "aesni.aesenclast" => Self::Round(EncryptLast, width),
            "aesni.aesdec" => Self::Round(Decrypt, width),
            "aesni.aesdeclast" => Self::Round(DecryptLast, width),
            "aesni.aesimc" if width == Xmm => Self::InverseMix,
            "aesni.aeskeygenassist" if width == Xmm => Self::KeyAssist,
            "pclmulqdq" => Self::CarrylessMultiply(width),
            _ => return None,
        })
    }
}

impl BitManipulation {
    fn named(name: &str) -> Option<Operation> {
        let (instruction, width) = name.strip_prefix("x86.bmi.")?.rsplit_once('.')?;
        let wide = match width {
            "32" => false,
            "64" => true,
            _ => return None,
        };
        let instruction = match instruction {
            "bextr" => Self::ExtractRange,
            "bzhi" => Self::ZeroHigh,
            "pdep" => Self::Deposit,
            "pext" => Self::ExtractMasked,
            _ => return None,
        };
        Some(Operation::BitManipulation { instruction, wide })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringResult {
    Mask,
    Index,
    Above,
    Carry,
    Overflow,
    Sign,
    Zero,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackedStrings {
    pub explicit_lengths: bool,
    pub result: StringResult,
}

impl PackedStrings {
    fn named(name: &str) -> Option<Self> {
        let operation = name.strip_prefix("x86.sse42.pcmp")?.strip_suffix("128")?;
        let (explicit_lengths, result) = if let Some(result) = operation.strip_prefix("estr") {
            (true, result)
        } else {
            (false, operation.strip_prefix("istr")?)
        };
        let result = match result {
            "m" => StringResult::Mask,
            "i" => StringResult::Index,
            "ia" => StringResult::Above,
            "ic" => StringResult::Carry,
            "io" => StringResult::Overflow,
            "is" => StringResult::Sign,
            "iz" => StringResult::Zero,
            _ => return None,
        };
        Some(Self {
            explicit_lengths,
            result,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum X86Control {
    Pause,
    FlushCacheLine { optimized: bool },
    LoadFence,
    StoreFence,
    FullFence,
    LoadMxcsr,
    StoreMxcsr,
    SaveFxState { wide: bool },
    RestoreFxState { wide: bool },
    ZeroVectors,
    ZeroVectorUpper,
}

impl X86Control {
    #[must_use]
    pub const fn instruction(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::FlushCacheLine { optimized: false } => "clflush",
            Self::FlushCacheLine { optimized: true } => "clflushopt",
            Self::LoadFence => "lfence",
            Self::StoreFence => "sfence",
            Self::FullFence => "mfence",
            Self::LoadMxcsr => "ldmxcsr",
            Self::StoreMxcsr => "stmxcsr",
            Self::SaveFxState { wide: false } => "fxsave",
            Self::SaveFxState { wide: true } => "fxsave64",
            Self::RestoreFxState { wide: false } => "fxrstor",
            Self::RestoreFxState { wide: true } => "fxrstor64",
            Self::ZeroVectors => "vzeroall",
            Self::ZeroVectorUpper => "vzeroupper",
        }
    }

    /// The exact native pointer's mutability for an instruction with a memory operand.
    #[must_use]
    pub const fn pointer_mutability(self) -> Option<bool> {
        match self {
            Self::FlushCacheLine { .. } | Self::LoadMxcsr | Self::RestoreFxState { .. } => {
                Some(false)
            }
            Self::StoreMxcsr | Self::SaveFxState { .. } => Some(true),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum X86State {
    Save { wide: bool },
    OptimizedSave { wide: bool },
    CompactSave { wide: bool },
    SupervisorSave { wide: bool },
    Restore { wide: bool },
    SupervisorRestore { wide: bool },
    WriteXcr,
}

impl X86State {
    fn named(name: &str) -> Option<Self> {
        let (stem, wide) = name
            .strip_suffix("64")
            .map_or((name, false), |stem| (stem, true));
        Some(match stem {
            "xsave" => Self::Save { wide },
            "xsaveopt" => Self::OptimizedSave { wide },
            "xsavec" => Self::CompactSave { wide },
            "xsaves" => Self::SupervisorSave { wide },
            "xrstor" => Self::Restore { wide },
            "xrstors" => Self::SupervisorRestore { wide },
            "xsetbv" if !wide => Self::WriteXcr,
            _ => return None,
        })
    }

    #[must_use]
    pub const fn instruction(self) -> &'static str {
        match self {
            Self::Save { wide: false } => "xsave",
            Self::Save { wide: true } => "xsave64",
            Self::OptimizedSave { wide: false } => "xsaveopt",
            Self::OptimizedSave { wide: true } => "xsaveopt64",
            Self::CompactSave { wide: false } => "xsavec",
            Self::CompactSave { wide: true } => "xsavec64",
            Self::SupervisorSave { wide: false } => "xsaves",
            Self::SupervisorSave { wide: true } => "xsaves64",
            Self::Restore { wide: false } => "xrstor",
            Self::Restore { wide: true } => "xrstor64",
            Self::SupervisorRestore { wide: false } => "xrstors",
            Self::SupervisorRestore { wide: true } => "xrstors64",
            Self::WriteXcr => "xsetbv",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatingLanes {
    pub doubles: bool,
    pub scalar: bool,
    pub wide: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarPredicate {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScalarCompare {
    pub doubles: bool,
    pub signaling: bool,
    pub predicate: ScalarPredicate,
}

impl ScalarCompare {
    fn named(name: &str) -> Option<Self> {
        let (extension, compare) = name.strip_prefix("x86.")?.split_once('.')?;
        let (condition, lane) = compare.split_once('.')?;
        let doubles = match (extension, lane) {
            ("sse", "ss") => false,
            ("sse2", "sd") => true,
            _ => return None,
        };
        let (signaling, condition) = if let Some(condition) = condition.strip_prefix("comi") {
            (true, condition)
        } else {
            (false, condition.strip_prefix("ucomi")?)
        };
        let predicate = match condition {
            "eq" => ScalarPredicate::Equal,
            "neq" => ScalarPredicate::NotEqual,
            "lt" => ScalarPredicate::Less,
            "le" => ScalarPredicate::LessEqual,
            "gt" => ScalarPredicate::Greater,
            "ge" => ScalarPredicate::GreaterEqual,
            _ => return None,
        };
        Some(Self {
            doubles,
            signaling,
            predicate,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarConversion {
    ToInteger {
        doubles: bool,
        truncate: bool,
        wide: bool,
    },
    NarrowDouble,
}

impl ScalarConversion {
    fn named(name: &str) -> Option<Self> {
        if name == "x86.sse2.cvtsd2ss" {
            return Some(Self::NarrowDouble);
        }
        let (name, wide) = name
            .strip_suffix("64")
            .map_or((name, false), |stem| (stem, true));
        let (doubles, truncate) = match name {
            "x86.sse.cvtss2si" => (false, false),
            "x86.sse.cvttss2si" => (false, true),
            "x86.sse2.cvtsd2si" => (true, false),
            "x86.sse2.cvttsd2si" => (true, true),
            _ => return None,
        };
        Some(Self::ToInteger {
            doubles,
            truncate,
            wide,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingTest {
    Zero,
    Carry,
    Neither,
}

impl FloatingTest {
    fn named(name: &str) -> Option<(FloatingLanes, Self)> {
        let (condition, shape) = name.strip_prefix("x86.avx.vtest")?.split_once('.')?;
        let condition = match condition {
            "z" => Self::Zero,
            "c" => Self::Carry,
            "nzc" => Self::Neither,
            _ => return None,
        };
        let (doubles, wide) = match shape {
            "ps" => (false, false),
            "pd" => (true, false),
            "ps.256" => (false, true),
            "pd.256" => (true, true),
            _ => return None,
        };
        Some((
            FloatingLanes {
                doubles,
                scalar: false,
                wide,
            },
            condition,
        ))
    }

    #[must_use]
    pub const fn flag_read(self) -> &'static str {
        match self {
            Self::Zero => "sete",
            Self::Carry => "setb",
            Self::Neither => "seta",
        }
    }
}

impl FloatingLanes {
    fn to_packed_integer(name: &str) -> Option<(Self, bool)> {
        let (family, form) = name.strip_prefix("x86.")?.split_once('.')?;
        let (doubles, truncate) = match (family, form) {
            ("sse2", "cvtps2dq") | ("avx", "cvt.ps2dq.256") => (false, false),
            ("sse2", "cvttps2dq") | ("avx", "cvtt.ps2dq.256") => (false, true),
            ("sse2", "cvtpd2dq") | ("avx", "cvt.pd2dq.256") => (true, false),
            ("sse2", "cvttpd2dq") | ("avx", "cvtt.pd2dq.256") => (true, true),
            _ => return None,
        };
        Some((
            Self {
                doubles,
                scalar: false,
                wide: family == "avx",
            },
            truncate,
        ))
    }

    fn approximation(name: &str) -> Option<(Self, bool)> {
        let (family, operation) = name.strip_prefix("x86.")?.split_once('.')?;
        let (action, shape) = operation.split_once('.')?;
        let square_root = match action {
            "rcp" => false,
            "rsqrt" => true,
            _ => return None,
        };
        let (scalar, wide) = match (family, shape) {
            ("sse", "ss") => (true, false),
            ("sse", "ps") => (false, false),
            ("avx", "ps.256") => (false, true),
            _ => return None,
        };
        Some((
            Self {
                doubles: false,
                scalar,
                wide,
            },
            square_root,
        ))
    }

    fn comparison(name: &str) -> Option<Self> {
        let (doubles, scalar, wide) = match name {
            "x86.sse.cmp.ps" => (false, false, false),
            "x86.sse.cmp.ss" => (false, true, false),
            "x86.sse2.cmp.pd" => (true, false, false),
            "x86.sse2.cmp.sd" => (true, true, false),
            "x86.avx.cmp.ps.256" => (false, false, true),
            "x86.avx.cmp.pd.256" => (true, false, true),
            _ => return None,
        };
        Some(Self {
            doubles,
            scalar,
            wide,
        })
    }

    fn extremum(name: &str) -> Option<(Self, bool)> {
        let (family, operation) = name.strip_prefix("x86.")?.split_once('.')?;
        let (action, shape) = operation.split_once('.')?;
        let maximum = match action {
            "max" => true,
            "min" => false,
            _ => return None,
        };
        let (doubles, scalar, wide) = match (family, shape) {
            ("sse", "ps") => (false, false, false),
            ("sse", "ss") => (false, true, false),
            ("sse2", "pd") => (true, false, false),
            ("sse2", "sd") => (true, true, false),
            ("avx", "ps.256") => (false, false, true),
            ("avx", "pd.256") => (true, false, true),
            _ => return None,
        };
        Some((
            Self {
                doubles,
                scalar,
                wide,
            },
            maximum,
        ))
    }

    fn immediate(name: &str) -> Option<(Self, FloatingImmediate)> {
        use FloatingImmediate::{Dot, Insert, Round};
        let (kind, doubles, scalar, wide) = match name {
            "x86.sse41.dpps" => (Dot, false, false, false),
            "x86.sse41.dppd" => (Dot, true, false, false),
            "x86.avx.dp.ps.256" => (Dot, false, false, true),
            "x86.sse41.insertps" => (Insert, false, false, false),
            "x86.sse41.round.ps" => (Round, false, false, false),
            "x86.sse41.round.pd" => (Round, true, false, false),
            "x86.sse41.round.ss" => (Round, false, true, false),
            "x86.sse41.round.sd" => (Round, true, true, false),
            "x86.avx.round.ps.256" => (Round, false, false, true),
            "x86.avx.round.pd.256" => (Round, true, false, true),
            _ => return None,
        };
        Some((
            Self {
                doubles,
                scalar,
                wide,
            },
            kind,
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatingImmediate {
    Dot,
    Insert,
    Round,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackedIntegerOp {
    MultiplyAddWords,
    MultiplyAddBytes,
    RoundedMultiply,
    SumAbsoluteDifferences,
    SignBytes,
    SignWords,
    SignDoublewords,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackedInteger {
    pub operation: PackedIntegerOp,
    pub wide: bool,
}

impl PackedInteger {
    fn named(name: &str) -> Option<Self> {
        use PackedIntegerOp::{
            MultiplyAddBytes, MultiplyAddWords, RoundedMultiply, SignBytes, SignDoublewords,
            SignWords, SumAbsoluteDifferences,
        };
        let (extension, operation) = name.strip_prefix("x86.")?.split_once('.')?;
        let operation = match (extension, operation) {
            ("sse2" | "avx2", "pmadd.wd") => MultiplyAddWords,
            ("sse2" | "avx2", "psad.bw") => SumAbsoluteDifferences,
            ("ssse3", "pmadd.ub.sw.128") | ("avx2", "pmadd.ub.sw") => MultiplyAddBytes,
            ("ssse3", "pmul.hr.sw.128") | ("avx2", "pmul.hr.sw") => RoundedMultiply,
            ("ssse3", "psign.b.128") | ("avx2", "psign.b") => SignBytes,
            ("ssse3", "psign.w.128") | ("avx2", "psign.w") => SignWords,
            ("ssse3", "psign.d.128") | ("avx2", "psign.d") => SignDoublewords,
            _ => return None,
        };
        Some(Self {
            operation,
            wide: extension == "avx2",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackedShuffle {
    Bytes128,
    Bytes256,
    Integers256,
    Floats256,
    FloatsInHalves { doubles: bool, wide: bool },
}

impl PackedShuffle {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "x86.ssse3.pshuf.b.128" => Self::Bytes128,
            "x86.avx2.pshuf.b" => Self::Bytes256,
            "x86.avx2.permd" => Self::Integers256,
            "x86.avx2.permps" => Self::Floats256,
            "x86.avx.vpermilvar.ps" => Self::FloatsInHalves {
                doubles: false,
                wide: false,
            },
            "x86.avx.vpermilvar.ps.256" => Self::FloatsInHalves {
                doubles: false,
                wide: true,
            },
            "x86.avx.vpermilvar.pd" => Self::FloatsInHalves {
                doubles: true,
                wide: false,
            },
            "x86.avx.vpermilvar.pd.256" => Self::FloatsInHalves {
                doubles: true,
                wide: true,
            },
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    Left,
    LogicalRight,
    ArithmeticRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackedShift {
    pub operation: Shift,
    pub lane_bits: u16,
    pub wide: bool,
}

impl PackedShift {
    fn named(name: &str) -> Option<Self> {
        let (extension, instruction) = name.strip_prefix("x86.")?.split_once('.')?;
        let wide = match extension {
            "sse2" => false,
            "avx2" => true,
            _ => return None,
        };
        let (operation, lane) = instruction.split_once('.')?;
        let operation = match operation {
            "psll" => Shift::Left,
            "psrl" => Shift::LogicalRight,
            "psra" => Shift::ArithmeticRight,
            _ => return None,
        };
        let lane_bits = match lane {
            "w" => 16,
            "d" => 32,
            "q" if operation != Shift::ArithmeticRight => 64,
            _ => return None,
        };
        Some(Self {
            operation,
            lane_bits,
            wide,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GatherLane {
    I32,
    I64,
    F32,
    F64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gather {
    pub lane: GatherLane,
    pub lanes: u8,
    pub offset_bits: u8,
    pub offsets: u8,
}

impl Gather {
    fn named(name: &str) -> Option<Self> {
        let (shape, wide) = name
            .strip_suffix(".256")
            .map_or((name, false), |base| (base, true));
        let (offset, data) = shape.split_once('.')?;
        let lane = match data {
            "d" => GatherLane::I32,
            "q" => GatherLane::I64,
            "ps" => GatherLane::F32,
            "pd" => GatherLane::F64,
            _ => return None,
        };
        let wide_lane = matches!(lane, GatherLane::I64 | GatherLane::F64);
        let (offset_bits, offsets, lanes) = match (offset, wide_lane, wide) {
            ("d", false, true) => (32, 8, 8),
            ("d", true, false) => (32, 4, 2),
            ("d", _, _) => (32, 4, 4),
            ("q", _, false) => (64, 2, if wide_lane { 2 } else { 4 }),
            ("q", _, true) => (64, 4, 4),
            _ => return None,
        };
        Some(Self {
            lane,
            lanes,
            offset_bits,
            offsets,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexedMemory {
    pub shape: Gather,
    pub store: bool,
    pub width: VectorWidth,
    pub unsigned_base: bool,
}

impl IndexedMemory {
    fn named(stem: &str) -> Option<Self> {
        let form = stem.strip_prefix("avx512.")?;
        let (store, form) = if let Some(gather) = form.strip_prefix("gather") {
            (false, gather)
        } else {
            (true, form.strip_prefix("scatter")?)
        };
        if let Some(wide) = form.strip_prefix('.').and_then(|s| s.strip_suffix(".512")) {
            return Self::full(store, wide);
        }
        let form = if store { form } else { form.strip_prefix('3')? };
        let (count, lane) = form.split_once('.')?;
        let (offset, encoded_lanes) = match count {
            "siv2" => (32, 2),
            "siv4" => (32, 4),
            "siv8" => (32, 8),
            "div2" => (64, 2),
            "div4" => (64, 4),
            "div8" => (64, 8),
            _ => return None,
        };
        let (lane, bits) = match lane {
            "si" => (GatherLane::I32, 32),
            "di" => (GatherLane::I64, 64),
            "sf" => (GatherLane::F32, 32),
            "df" => (GatherLane::F64, 64),
            _ => return None,
        };
        let width = match u16::from(encoded_lanes) * bits {
            128 => VectorWidth::Xmm,
            256 => VectorWidth::Ymm,
            _ => return None,
        };
        let (lanes, offsets) = if offset == 64 && bits == 32 {
            // The declaration names the encoding width in dwords, not the
            // number of qword indices or lanes used by the shorter result.
            ((encoded_lanes / 2).max(4), encoded_lanes / 2)
        } else {
            (encoded_lanes, encoded_lanes.max(128 / offset))
        };
        Some(Self {
            shape: Gather {
                lane,
                lanes,
                offset_bits: offset,
                offsets,
            },
            store,
            width,
            unsigned_base: !store
                && width == VectorWidth::Xmm
                && matches!(
                    (lane, offset),
                    (GatherLane::F32, 32) | (GatherLane::I32, 64)
                ),
        })
    }

    fn full(store: bool, name: &str) -> Option<Self> {
        let (offset_bits, data) = if let Some(data) = name.strip_prefix('d') {
            (32, data)
        } else {
            (64, name.strip_prefix('q')?)
        };
        let (lane, bits) = match data {
            "pi" => (GatherLane::I32, 32),
            "pq" => (GatherLane::I64, 64),
            "ps" => (GatherLane::F32, 32),
            "pd" => (GatherLane::F64, 64),
            _ => return None,
        };
        let active = 512 / u16::from(offset_bits.max(bits));
        let lanes = u8::try_from(active).ok()?;
        Some(Self {
            shape: Gather {
                lane,
                lanes,
                offset_bits,
                offsets: lanes,
            },
            store,
            width: VectorWidth::Zmm,
            unsigned_base: false,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Intrinsic {
    pub operation: Operation,
    pub bits: u16,
}
impl Intrinsic {
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        let name = name.strip_prefix("llvm.")?;
        if name == "prefetch.p0" {
            return Some(Self {
                operation: Operation::CachePrefetch,
                bits: 0,
            });
        }
        if let Some(operation) = x86_operation(name) {
            return Some(Self { operation, bits: 0 });
        }
        let parsed = name.rsplit_once(".i").and_then(|(name, width)| {
            let bits = match width {
                "8" => 8,
                "16" => 16,
                "32" => 32,
                "64" => 64,
                "128" => 128,
                _ => return None,
            };
            let operation = match name {
                "ctpop" => Operation::Population,
                "bitreverse" => Operation::ReverseBits,
                "bswap" if bits != 8 => Operation::SwapBytes,
                _ => return None,
            };
            Some(Self { operation, bits })
        });
        Some(parsed.unwrap_or(Self {
            operation: Operation::Unsupported,
            bits: 0,
        }))
    }
}

fn packed_crypto_operation(stem: &str) -> Option<Operation> {
    PackedCrypto::named(stem)
        .map(Operation::PackedCrypto)
        .or_else(|| Galois::named(stem))
        .or_else(|| HashRounds::named(stem).map(Operation::HashRounds))
}

fn x86_vector_operation(stem: &str) -> Option<Operation> {
    packed_crypto_operation(stem)
        .or_else(|| VectorMask::named(stem).map(Operation::VectorMask))
        .or_else(|| {
            Some(Operation::ScalarMaskCompare(match stem {
                "avx512.vcomi.ss" => MaskLanes::Single,
                "avx512.vcomi.sd" => MaskLanes::Double,
                "avx512fp16.vcomi.sh" => MaskLanes::Half,
                _ => return None,
            }))
        })
        .or_else(|| IntegerFloat::named(stem).map(Operation::IntegerFloat))
        .or_else(|| FloatInteger::named(stem).map(Operation::FloatInteger))
        .or_else(|| GprConversion::named(stem).map(Operation::GprConversion))
        .or_else(|| FloatTransform::named(stem).map(Operation::FloatTransform))
        .or_else(|| FloatFixup::named(stem).map(Operation::FloatFixup))
        .or_else(|| FloatCast::named(stem).map(Operation::FloatCast))
        .or_else(|| Bfloat::named(stem).map(Operation::Bfloat))
        .or_else(|| IntegerMask::named(stem).map(Operation::IntegerMask))
        .or_else(|| RoundedMath::named(stem).map(Operation::RoundedMath))
        .or_else(|| FusedMath::named(stem).map(Operation::FusedMath))
        .or_else(|| ComplexHalf::named(stem).map(Operation::ComplexHalf))
        .or_else(|| {
            stem.strip_prefix("avx512.")
                .and_then(EvexInteger::named)
                .map(Operation::EvexInteger)
        })
        .or_else(|| packed_ternary_logic(stem))
        .or_else(|| TwoTablePermute::named(stem).map(Operation::TwoTablePermute))
        .or_else(|| MaskedCompaction::named(stem).map(Operation::MaskedCompaction))
        .or_else(|| IndexedMemory::named(stem).map(Operation::Avx512IndexedMemory))
        .or_else(|| MaskedNarrowing::named(stem).map(Operation::MaskedNarrowing))
        .or_else(|| DotProduct::named(stem).map(Operation::DotProduct))
        .or_else(|| X86State::named(stem).map(Operation::X86State))
        .or_else(|| ProcessorRead::named(stem).map(Operation::ProcessorRead))
}

fn x86_operation(name: &str) -> Option<Operation> {
    let stem = name.strip_prefix("x86.")?;
    if let Some(operation) = x86_vector_operation(stem) {
        return Some(operation);
    }
    match stem {
        "sse2.pause" => Some(Operation::X86Control(X86Control::Pause)),
        "sse2.clflush" => Some(Operation::X86Control(X86Control::FlushCacheLine {
            optimized: false,
        })),
        "clflushopt" => Some(Operation::X86Control(X86Control::FlushCacheLine {
            optimized: true,
        })),
        "sse2.lfence" => Some(Operation::X86Control(X86Control::LoadFence)),
        "sse.sfence" => Some(Operation::X86Control(X86Control::StoreFence)),
        "sse2.mfence" => Some(Operation::X86Control(X86Control::FullFence)),
        "sse.ldmxcsr" => Some(Operation::X86Control(X86Control::LoadMxcsr)),
        "sse.stmxcsr" => Some(Operation::X86Control(X86Control::StoreMxcsr)),
        "fxsave" => Some(Operation::X86Control(X86Control::SaveFxState {
            wide: false,
        })),
        "fxsave64" => Some(Operation::X86Control(X86Control::SaveFxState {
            wide: true,
        })),
        "fxrstor" => Some(Operation::X86Control(X86Control::RestoreFxState {
            wide: false,
        })),
        "fxrstor64" => Some(Operation::X86Control(X86Control::RestoreFxState {
            wide: true,
        })),
        "avx.vzeroall" => Some(Operation::X86Control(X86Control::ZeroVectors)),
        "avx.vzeroupper" => Some(Operation::X86Control(X86Control::ZeroVectorUpper)),
        "xgetbv" => Some(Operation::ReadXcr),
        "addcarry.32" => Some(Operation::Carry {
            subtract: false,
            wide: false,
        }),
        "addcarry.64" => Some(Operation::Carry {
            subtract: false,
            wide: true,
        }),
        "subborrow.32" => Some(Operation::Carry {
            subtract: true,
            wide: false,
        }),
        "subborrow.64" => Some(Operation::Carry {
            subtract: true,
            wide: true,
        }),
        "sse2.maskmov.dqu" => Some(Operation::Sse2MaskedStore),
        "sse3.ldu.dq" => Some(Operation::UnalignedIntegerLoad { wide: false }),
        "avx.ldu.dq.256" => Some(Operation::UnalignedIntegerLoad { wide: true }),
        "sse42.crc32.32.8" => Some(Operation::Crc32(InputWidth::Byte)),
        "sse42.crc32.32.16" => Some(Operation::Crc32(InputWidth::Word)),
        "sse42.crc32.32.32" => Some(Operation::Crc32(InputWidth::Doubleword)),
        "sse42.crc32.64.64" => Some(Operation::Crc32(InputWidth::Quadword)),
        "sse41.mpsadbw" => Some(Operation::SlidingSad { wide: false }),
        "avx2.mpsadbw" => Some(Operation::SlidingSad { wide: true }),
        "sse41.ptestnzc" => Some(Operation::PackedTest { wide: false }),
        "avx.ptestnzc.256" => Some(Operation::PackedTest { wide: true }),
        "sse41.phminposuw" => Some(Operation::MinimumWordPosition),
        _ => name
            .strip_prefix("x86.avx2.gather.")
            .and_then(Gather::named)
            .map(Operation::Avx2Gather)
            .or_else(|| BitManipulation::named(name))
            .or_else(|| PackedShuffle::named(name).map(Operation::PackedShuffle))
            .or_else(|| PackedStrings::named(name).map(Operation::StringCompare))
            .or_else(|| {
                FloatingTest::named(name)
                    .map(|(lanes, condition)| Operation::FloatingTest { lanes, condition })
            })
            .or_else(|| FloatingLanes::comparison(name).map(Operation::FloatingCompare))
            .or_else(|| ScalarConversion::named(name).map(Operation::ScalarConversion))
            .or_else(|| ScalarCompare::named(name).map(Operation::ScalarCompare))
            .or_else(|| {
                FloatingLanes::to_packed_integer(name)
                    .map(|(lanes, truncate)| Operation::PackedFloatToInteger { lanes, truncate })
            })
            .or_else(|| {
                FloatingLanes::approximation(name).map(|(lanes, square_root)| {
                    Operation::FloatingApproximation { lanes, square_root }
                })
            })
            .or_else(|| {
                FloatingLanes::extremum(name)
                    .map(|(lanes, maximum)| Operation::FloatingExtremum { lanes, maximum })
            })
            .or_else(|| {
                FloatingLanes::immediate(name)
                    .map(|(lanes, kind)| Operation::FloatingImmediate { lanes, kind })
            })
            .or_else(|| PackedInteger::named(name).map(Operation::PackedInteger))
            .or_else(|| PackedShift::named(name).map(Operation::PackedShift)),
    }
}

#[derive(Default)]
pub(crate) struct Catalog {
    entries: HashMap<SymbolNameId, Intrinsic>,
}
impl Catalog {
    pub(crate) fn record(
        &mut self,
        id: SymbolNameId,
        intrinsic: Intrinsic,
        pay: &mut impl FnMut(Growth) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if self.entries.contains_key(&id) {
            return Ok(());
        }
        if self.entries.len() >= 100_000 {
            return Err("LLVM symbol catalog exceeds profile budget");
        }
        pay(retained::Growth::map::<SymbolNameId, Intrinsic>(
            self.entries.len(),
            self.entries.capacity(),
            1,
        ))?;
        self.entries
            .try_reserve(1)
            .map_err(|_| "LLVM symbol allocation failed")?;
        self.entries.insert(id, intrinsic);
        Ok(())
    }
    pub(crate) fn get(&self, id: SymbolNameId) -> Option<Intrinsic> {
        self.entries.get(&id).copied()
    }

    pub(crate) fn rows(&self) -> impl Iterator<Item = (SymbolNameId, Intrinsic)> + '_ {
        self.entries
            .iter()
            .map(|(&name, &intrinsic)| (name, intrinsic))
    }
}
