use super::{DefId, Graph, Kind, Role, WireResult};
use crate::literal::number::FloatType;
use crate::syntax::BinaryOp;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::names) enum TypeAssertion {
    Inhabited,
    Zero,
    Uninitialized,
}

impl TypeAssertion {
    pub(in crate::names) fn message(self, ty: &str) -> String {
        match self {
            Self::Inhabited => format!("attempted to instantiate uninhabited type `{ty}`"),
            Self::Zero => format!("attempted to zero-initialize type `{ty}`, which is invalid"),
            Self::Uninitialized => {
                format!("attempted to leave type `{ty}` uninitialized, which is invalid")
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::names) enum SimdArithmetic {
    Binary(BinaryOp),
    Negate,
    Absolute,
    Extremum { maximum: bool },
    Saturating { add: bool },
    Bits(IntBits),
    Float(FloatMath),
    Funnel { left: bool },
    CarrylessMultiply,
}

impl SimdArithmetic {
    pub(in crate::names) fn arity(self) -> usize {
        match self {
            Self::Negate | Self::Absolute | Self::Bits(_) => 1,
            Self::Funnel { .. } => 3,
            Self::Float(operation) => operation.arity(),
            _ => 2,
        }
    }

    pub(in crate::names) fn requires_integer(self) -> bool {
        matches!(
            self,
            Self::Binary(
                BinaryOp::Shl
                    | BinaryOp::Shr
                    | BinaryOp::BitAnd
                    | BinaryOp::BitOr
                    | BinaryOp::BitXor
            ) | Self::Saturating { .. }
                | Self::Bits(_)
                | Self::Funnel { .. }
                | Self::CarrylessMultiply
        )
    }

    pub(in crate::names) fn requires_float(self) -> bool {
        matches!(
            self,
            Self::Absolute | Self::Extremum { .. } | Self::Float(_)
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::names) enum FloatMath {
    Ceil,
    Floor,
    Round,
    RoundEven,
    Trunc,
    Sqrt,
    Fma,
    Sin,
    Cos,
    Exp,
    Exp2,
    Log10,
    Log2,
    Log,
    Pow,
    PowI,
    Minimum,
    Maximum,
    MinimumNumber,
    MaximumNumber,
    CopySign,
}

#[derive(Clone, Copy)]
pub(in crate::names) enum FloatBits {
    Absolute,
    CopySign,
    Extremum { maximum: bool, propagate_nan: bool },
}

impl FloatMath {
    pub(in crate::names) fn arity(self) -> usize {
        match self {
            Self::Fma => 3,
            Self::Pow
            | Self::PowI
            | Self::Minimum
            | Self::Maximum
            | Self::MinimumNumber
            | Self::MaximumNumber
            | Self::CopySign => 2,
            _ => 1,
        }
    }

    pub(in crate::names) fn const_callable(self) -> bool {
        matches!(
            self,
            Self::Ceil | Self::Floor | Self::Round | Self::RoundEven | Self::Trunc | Self::Fma
        ) || self.bits().is_some()
    }

    pub(in crate::names) fn bits(self) -> Option<FloatBits> {
        use FloatBits::Extremum;
        Some(match self {
            Self::Minimum => Extremum {
                maximum: false,
                propagate_nan: true,
            },
            Self::Maximum => Extremum {
                maximum: true,
                propagate_nan: true,
            },
            Self::MinimumNumber => Extremum {
                maximum: false,
                propagate_nan: false,
            },
            Self::MaximumNumber => Extremum {
                maximum: true,
                propagate_nan: false,
            },
            Self::CopySign => FloatBits::CopySign,
            _ => return None,
        })
    }

    pub(in crate::names) fn owns_symbol(name: &str) -> bool {
        let base = name
            .strip_suffix("f128")
            .or_else(|| name.strip_suffix('f'))
            .unwrap_or(name);
        matches!(
            base,
            "ceil"
                | "floor"
                | "round"
                | "roundeven"
                | "trunc"
                | "sqrt"
                | "fma"
                | "sin"
                | "cos"
                | "exp"
                | "exp2"
                | "log10"
                | "log2"
                | "log"
                | "pow"
                | "__powisf2"
                | "__powidf2"
                | "__powitf2"
        )
    }

    pub(in crate::names) fn symbol(self, width: FloatType) -> &'static str {
        use FloatMath::{
            Ceil, CopySign, Cos, Exp, Exp2, Floor, Fma, Log, Log2, Log10, Maximum, MaximumNumber,
            Minimum, MinimumNumber, Pow, PowI, Round, RoundEven, Sin, Sqrt, Trunc,
        };
        let names = match self {
            Ceil => ["ceilf", "ceil", "ceilf128"],
            Floor => ["floorf", "floor", "floorf128"],
            Round => ["roundf", "round", "roundf128"],
            RoundEven => ["roundevenf", "roundeven", "roundevenf128"],
            Trunc => ["truncf", "trunc", "truncf128"],
            Sqrt => ["sqrtf", "sqrt", "sqrtf128"],
            Fma => ["fmaf", "fma", "fmaf128"],
            Sin => ["sinf", "sin", "sinf128"],
            Cos => ["cosf", "cos", "cosf128"],
            Exp => ["expf", "exp", "expf128"],
            Exp2 => ["exp2f", "exp2", "exp2f128"],
            Log10 => ["log10f", "log10", "log10f128"],
            Log2 => ["log2f", "log2", "log2f128"],
            Log => ["logf", "log", "logf128"],
            Pow => ["powf", "pow", "powf128"],
            PowI => ["__powisf2", "__powidf2", "__powitf2"],
            Minimum | Maximum | MinimumNumber | MaximumNumber | CopySign => {
                unreachable!("inline float operation has no symbol")
            }
        };
        names[match width {
            FloatType::F32 => 0,
            FloatType::F64 => 1,
            FloatType::F128 => 2,
            FloatType::F16 => unreachable!("half math selects a wider runtime operation"),
        }]
    }
}

#[derive(Clone, Copy)]
pub(in crate::names) enum IntArithmetic {
    Exact,
    Overflowing,
    Unchecked,
    Wrapping,
    Saturating,
}

#[derive(Clone, Copy)]
pub(in crate::names) enum IntBits {
    SwapBytes,
    Reverse,
    LeadingZeros,
    Population,
    TrailingZeros,
}

impl IntBits {
    pub(in crate::names) fn evaluate(self, bits: u128, width: u32) -> u128 {
        let padding = 128 - width;
        match self {
            Self::SwapBytes => bits.swap_bytes() >> padding,
            Self::Reverse => bits.reverse_bits() >> padding,
            Self::LeadingZeros => u128::from(bits.leading_zeros() - padding),
            Self::Population => u128::from(bits.count_ones()),
            Self::TrailingZeros => u128::from(bits.trailing_zeros().min(width)),
        }
    }

    pub(in crate::names) fn returns_count(self) -> bool {
        matches!(
            self,
            Self::LeadingZeros | Self::TrailingZeros | Self::Population
        )
    }
}

#[derive(Clone, Copy)]
pub(in crate::names) enum SimdReduction {
    Binary { operator: BinaryOp, seeded: bool },
    Mask { all: bool },
    Extremum { maximum: bool },
}

impl SimdReduction {
    pub(in crate::names) fn requires_integer(self) -> bool {
        !matches!(
            self,
            Self::Binary {
                operator: BinaryOp::Add | BinaryOp::Mul,
                ..
            }
        )
    }
}

macro_rules! intrinsics {
    (
        $($operation:ident = $name:literal,)+
        ;
        float {
            $($family:ident:
                $half:ident = $half_name:literal, $single:ident = $single_name:literal,
                $double:ident = $double_name:literal, $quad:ident = $quad_name:literal;
            )+
        }
    ) => {
        #[derive(Clone, Copy, Eq, PartialEq)]
        #[repr(u16)]
        pub(in crate::names) enum SourceIntrinsic { $($operation,)+ $($half, $single, $double, $quad,)+ }

        impl SourceIntrinsic {
            const ALL: &'static [Self] = &[$(Self::$operation,)+ $(Self::$half, Self::$single, Self::$double, Self::$quad,)+];
            pub(in crate::names) const CLAIM_WORDS: usize = Self::ALL.len().div_ceil(64);

            pub(in crate::names) fn named(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$operation),)+
                    $(
                        $half_name => Some(Self::$half), $single_name => Some(Self::$single),
                        $double_name => Some(Self::$double), $quad_name => Some(Self::$quad),
                    )+
                    _ => None,
                }
            }

            pub(in crate::names) fn name(self) -> &'static str {
                match self {
                    $(Self::$operation => $name,)+
                    $(
                        Self::$half => $half_name, Self::$single => $single_name,
                        Self::$double => $double_name, Self::$quad => $quad_name,
                    )+
                }
            }

            pub(in crate::names) fn float_math(self) -> Option<(FloatMath, FloatType)> {
                Some(match self {
                    $(
                        Self::$half => (FloatMath::$family, FloatType::F16),
                        Self::$single => (FloatMath::$family, FloatType::F32),
                        Self::$double => (FloatMath::$family, FloatType::F64),
                        Self::$quad => (FloatMath::$family, FloatType::F128),
                    )+
                    _ => return None,
                })
            }
        }
    };
}

// Keep the lane count and layout payload together in the compact instance record.
#[derive(Clone, Copy)]
pub(in crate::names) struct SimdIntrinsic(u8);

impl SimdIntrinsic {
    const FIRST: usize = SourceIntrinsic::SimdInsert as usize;
    const LAST: usize = SourceIntrinsic::SimdFlog as usize;

    pub(in crate::names) fn from_source(operation: SourceIntrinsic) -> Option<Self> {
        let ordinal = operation as usize;
        if !(Self::FIRST..=Self::LAST).contains(&ordinal) {
            return None;
        }
        u8::try_from(ordinal - Self::FIRST).ok().map(Self)
    }

    pub(in crate::names) fn source(self) -> SourceIntrinsic {
        SourceIntrinsic::ALL[Self::FIRST + usize::from(self.0)]
    }
}

const _: () = assert!(SimdIntrinsic::LAST - SimdIntrinsic::FIRST <= u8::MAX as usize);

intrinsics! {
    WriteBoxViaMove = "write_box_via_move",
    Transmute = "transmute",
    TransmuteUnchecked = "transmute_unchecked",
    OffsetOf = "offset_of",
    Abort = "abort",
    Forget = "forget",
    CountOnes = "ctpop",
    LeadingZeros = "ctlz",
    LeadingZerosNonzero = "ctlz_nonzero",
    TrailingZeros = "cttz",
    TrailingZerosNonzero = "cttz_nonzero",
    SwapBytes = "bswap",
    ReverseBits = "bitreverse",
    ThreeWayCompare = "three_way_compare",
    DisjointBitOr = "disjoint_bitor",
    AddWithOverflow = "add_with_overflow",
    SubWithOverflow = "sub_with_overflow",
    MulWithOverflow = "mul_with_overflow",
    CarryingMulAdd = "carrying_mul_add",
    ExactDiv = "exact_div",
    UncheckedDiv = "unchecked_div",
    UncheckedRem = "unchecked_rem",
    UncheckedShl = "unchecked_shl",
    UncheckedShr = "unchecked_shr",
    UncheckedAdd = "unchecked_add",
    UncheckedSub = "unchecked_sub",
    UncheckedMul = "unchecked_mul",
    WrappingAdd = "wrapping_add",
    WrappingSub = "wrapping_sub",
    WrappingMul = "wrapping_mul",
    SaturatingAdd = "saturating_add",
    SaturatingSub = "saturating_sub",
    RotateLeft = "rotate_left",
    RotateRight = "rotate_right",
    UncheckedFunnelShl = "unchecked_funnel_shl",
    UncheckedFunnelShr = "unchecked_funnel_shr",
    CarrylessMul = "carryless_mul",
    BlackBox = "black_box",
    ColdPath = "cold_path",
    SelectUnpredictable = "select_unpredictable",
    UbChecks = "ub_checks",
    PtrMetadata = "ptr_metadata",
    CallerLocation = "caller_location",
    SveTupleCreate2 = "sve_tuple_create2",
    SveTupleCreate3 = "sve_tuple_create3",
    SveTupleCreate4 = "sve_tuple_create4",
    SveTupleGet = "sve_tuple_get",
    SveTupleSet = "sve_tuple_set",
    SimdInsert = "simd_insert",
    SimdExtract = "simd_extract",
    SimdInsertDyn = "simd_insert_dyn",
    SimdExtractDyn = "simd_extract_dyn",
    SimdSplat = "simd_splat",
    SimdAdd = "simd_add",
    SimdSub = "simd_sub",
    SimdMul = "simd_mul",
    SimdDiv = "simd_div",
    SimdRem = "simd_rem",
    SimdShl = "simd_shl",
    SimdShr = "simd_shr",
    SimdFunnelShl = "simd_funnel_shl",
    SimdFunnelShr = "simd_funnel_shr",
    SimdCarrylessMul = "simd_carryless_mul",
    SimdAnd = "simd_and",
    SimdOr = "simd_or",
    SimdXor = "simd_xor",
    SimdCast = "simd_cast",
    SimdAs = "simd_as",
    SimdNeg = "simd_neg",
    SimdFabs = "simd_fabs",
    SimdMinimumNumberNsz = "simd_minimum_number_nsz",
    SimdMaximumNumberNsz = "simd_maximum_number_nsz",
    SimdEq = "simd_eq",
    SimdNe = "simd_ne",
    SimdLt = "simd_lt",
    SimdLe = "simd_le",
    SimdGt = "simd_gt",
    SimdGe = "simd_ge",
    SimdShuffle = "simd_shuffle",
    SimdGather = "simd_gather",
    SimdScatter = "simd_scatter",
    SimdMaskedLoad = "simd_masked_load",
    SimdMaskedStore = "simd_masked_store",
    SimdSaturatingAdd = "simd_saturating_add",
    SimdSaturatingSub = "simd_saturating_sub",
    SimdReduceAddOrdered = "simd_reduce_add_ordered",
    SimdReduceAddUnordered = "simd_reduce_add_unordered",
    SimdReduceMulOrdered = "simd_reduce_mul_ordered",
    SimdReduceMulUnordered = "simd_reduce_mul_unordered",
    SimdReduceAll = "simd_reduce_all",
    SimdReduceAny = "simd_reduce_any",
    SimdReduceMin = "simd_reduce_min",
    SimdReduceMax = "simd_reduce_max",
    SimdReduceAnd = "simd_reduce_and",
    SimdReduceOr = "simd_reduce_or",
    SimdReduceXor = "simd_reduce_xor",
    SimdBitmask = "simd_bitmask",
    SimdSelect = "simd_select",
    SimdSelectBitmask = "simd_select_bitmask",
    SimdArithOffset = "simd_arith_offset",
    SimdCastPtr = "simd_cast_ptr",
    SimdExposeProvenance = "simd_expose_provenance",
    SimdWithExposedProvenance = "simd_with_exposed_provenance",
    SimdBswap = "simd_bswap",
    SimdBitreverse = "simd_bitreverse",
    SimdCtlz = "simd_ctlz",
    SimdCtpop = "simd_ctpop",
    SimdCttz = "simd_cttz",
    SimdCeil = "simd_ceil",
    SimdFloor = "simd_floor",
    SimdRound = "simd_round",
    SimdRoundTiesEven = "simd_round_ties_even",
    SimdTrunc = "simd_trunc",
    SimdFsqrt = "simd_fsqrt",
    SimdFma = "simd_fma",
    SimdRelaxedFma = "simd_relaxed_fma",
    SimdFsin = "simd_fsin",
    SimdFcos = "simd_fcos",
    SimdFexp = "simd_fexp",
    SimdFexp2 = "simd_fexp2",
    SimdFlog10 = "simd_flog10",
    SimdFlog2 = "simd_flog2",
    SimdFlog = "simd_flog",
    AtomicCompareExchange = "atomic_cxchg",
    AtomicCompareExchangeWeak = "atomic_cxchgweak",
    AtomicLoad = "atomic_load",
    AtomicStore = "atomic_store",
    AtomicSwap = "atomic_xchg",
    AtomicAdd = "atomic_xadd",
    AtomicSub = "atomic_xsub",
    AtomicAnd = "atomic_and",
    AtomicNand = "atomic_nand",
    AtomicOr = "atomic_or",
    AtomicXor = "atomic_xor",
    AtomicMax = "atomic_max",
    AtomicMin = "atomic_min",
    AtomicUnsignedMin = "atomic_umin",
    AtomicUnsignedMax = "atomic_umax",
    AtomicFence = "atomic_fence",
    AtomicSignalFence = "atomic_singlethreadfence",
    PrefetchReadData = "prefetch_read_data",
    PrefetchWriteData = "prefetch_write_data",
    PrefetchReadInstruction = "prefetch_read_instruction",
    PrefetchWriteInstruction = "prefetch_write_instruction",
    Breakpoint = "breakpoint",
    RustcPeek = "rustc_peek",
    Unreachable = "unreachable",
    Assume = "assume",
    AssertInhabited = "assert_inhabited",
    AssertZeroValid = "assert_zero_valid",
    AssertUninitializedValid = "assert_mem_uninitialized_valid",
    NeedsDrop = "needs_drop",
    Offset = "offset",
    ArithOffset = "arith_offset",
    SliceGetUnchecked = "slice_get_unchecked",
    PtrMask = "ptr_mask",
    ReadViaCopy = "read_via_copy",
    WriteViaMove = "write_via_move",
    NontemporalStore = "nontemporal_store",
    PtrOffsetFrom = "ptr_offset_from",
    PtrOffsetFromUnsigned = "ptr_offset_from_unsigned",
    PtrGuaranteedCmp = "ptr_guaranteed_cmp",
    RawEq = "raw_eq",
    CompareBytes = "compare_bytes",
    ConstEvalSelect = "const_eval_select",
    IsValStaticallyKnown = "is_val_statically_known",
    TypedSwapNonoverlapping = "typed_swap_nonoverlapping",
    OverflowChecks = "overflow_checks",
    ConstAllocate = "const_allocate",
    ConstDeallocate = "const_deallocate",
    ConstMakeGlobal = "const_make_global",
    ContractCheckRequires = "contract_check_requires",
    ContractCheckEnsures = "contract_check_ensures",
    VtableSize = "vtable_size",
    VtableAlign = "vtable_align",
    SizeOf = "size_of",
    AlignOf = "align_of",
    SizeOfVal = "size_of_val",
    AlignOfVal = "align_of_val",
    FieldOffset = "field_offset",
    VariantCount = "variant_count",
    Copy = "copy",
    CopyNonoverlapping = "copy_nonoverlapping",
    WriteBytes = "write_bytes",
    DiscriminantValue = "discriminant_value",
    CatchUnwind = "catch_unwind",
    VolatileCopyNonoverlapping = "volatile_copy_nonoverlapping_memory",
    VolatileCopy = "volatile_copy_memory",
    VolatileFill = "volatile_set_memory",
    VolatileLoad = "volatile_load",
    VolatileStore = "volatile_store",
    UnalignedVolatileLoad = "unaligned_volatile_load",
    UnalignedVolatileStore = "unaligned_volatile_store",
    FloatAddFast = "fadd_fast",
    FloatSubFast = "fsub_fast",
    FloatMulFast = "fmul_fast",
    FloatDivFast = "fdiv_fast",
    FloatRemFast = "frem_fast",
    FloatAddAlgebraic = "fadd_algebraic",
    FloatSubAlgebraic = "fsub_algebraic",
    FloatMulAlgebraic = "fmul_algebraic",
    FloatDivAlgebraic = "fdiv_algebraic",
    FloatRemAlgebraic = "frem_algebraic",
    FloatToIntUnchecked = "float_to_int_unchecked",
    FloatAbs = "fabs",
    TypeIdentity = "type_id",
    TypeIdentityEq = "type_id_eq",
    TypeIdentitySize = "size_of_type_id",
    TypeIdentityVariants = "type_id_variants",
    TypeIdentityFields = "type_id_fields",
    FieldActualIdentity = "field_representing_type_actual_type_id",
    TypeIdentityVtable = "type_id_vtable",
    TypeIdentityField = "type_id_field_representing_type",
    AggregateRawPtr = "aggregate_raw_ptr",
    TypeInfo = "type_of",
    TypeName = "type_name",
    Autodiff = "autodiff",
    Offload = "offload",
    ReturnAddress = "return_address",
    VaArg = "va_arg",
    VaCopy = "va_copy",
    VaEnd = "va_end",
    ;
    float {
        Sqrt: SqrtF16 = "sqrtf16", SqrtF32 = "sqrtf32", SqrtF64 = "sqrtf64", SqrtF128 = "sqrtf128";
        PowI: PowIF16 = "powif16", PowIF32 = "powif32", PowIF64 = "powif64", PowIF128 = "powif128";
        Sin: SinF16 = "sinf16", SinF32 = "sinf32", SinF64 = "sinf64", SinF128 = "sinf128";
        Cos: CosF16 = "cosf16", CosF32 = "cosf32", CosF64 = "cosf64", CosF128 = "cosf128";
        Pow: PowF16 = "powf16", PowF32 = "powf32", PowF64 = "powf64", PowF128 = "powf128";
        Exp: ExpF16 = "expf16", ExpF32 = "expf32", ExpF64 = "expf64", ExpF128 = "expf128";
        Exp2: Exp2F16 = "exp2f16", Exp2F32 = "exp2f32", Exp2F64 = "exp2f64", Exp2F128 = "exp2f128";
        Log: LogF16 = "logf16", LogF32 = "logf32", LogF64 = "logf64", LogF128 = "logf128";
        Log10: Log10F16 = "log10f16", Log10F32 = "log10f32", Log10F64 = "log10f64", Log10F128 = "log10f128";
        Log2: Log2F16 = "log2f16", Log2F32 = "log2f32", Log2F64 = "log2f64", Log2F128 = "log2f128";
        Fma: FmaF16 = "fmaf16", FmaF32 = "fmaf32", FmaF64 = "fmaf64", FmaF128 = "fmaf128";
        Fma: MulAddF16 = "fmuladdf16", MulAddF32 = "fmuladdf32", MulAddF64 = "fmuladdf64", MulAddF128 = "fmuladdf128";
        Floor: FloorF16 = "floorf16", FloorF32 = "floorf32", FloorF64 = "floorf64", FloorF128 = "floorf128";
        Ceil: CeilF16 = "ceilf16", CeilF32 = "ceilf32", CeilF64 = "ceilf64", CeilF128 = "ceilf128";
        Trunc: TruncF16 = "truncf16", TruncF32 = "truncf32", TruncF64 = "truncf64", TruncF128 = "truncf128";
        RoundEven: RoundEvenF16 = "round_ties_even_f16", RoundEvenF32 = "round_ties_even_f32",
            RoundEvenF64 = "round_ties_even_f64", RoundEvenF128 = "round_ties_even_f128";
        Round: RoundF16 = "roundf16", RoundF32 = "roundf32", RoundF64 = "roundf64", RoundF128 = "roundf128";
        Minimum: MinimumF16 = "minimumf16", MinimumF32 = "minimumf32", MinimumF64 = "minimumf64", MinimumF128 = "minimumf128";
        Maximum: MaximumF16 = "maximumf16", MaximumF32 = "maximumf32", MaximumF64 = "maximumf64", MaximumF128 = "maximumf128";
        MinimumNumber: MinimumNumberF16 = "minimum_number_nsz_f16", MinimumNumberF32 = "minimum_number_nsz_f32", MinimumNumberF64 = "minimum_number_nsz_f64", MinimumNumberF128 = "minimum_number_nsz_f128";
        MaximumNumber: MaximumNumberF16 = "maximum_number_nsz_f16", MaximumNumberF32 = "maximum_number_nsz_f32", MaximumNumberF64 = "maximum_number_nsz_f64", MaximumNumberF128 = "maximum_number_nsz_f128";
        CopySign: CopySignF16 = "copysignf16", CopySignF32 = "copysignf32", CopySignF64 = "copysignf64", CopySignF128 = "copysignf128";
    }
}

impl SourceIntrinsic {
    pub(in crate::names) fn memory(self) -> Option<crate::names::external::MemoryOp> {
        use crate::names::external::MemoryOp;
        Some(match self {
            Self::ReadViaCopy => MemoryOp::Read,
            Self::WriteViaMove => MemoryOp::Write,
            Self::NontemporalStore => MemoryOp::WriteNontemporal,
            Self::Copy => MemoryOp::Copy,
            Self::CopyNonoverlapping => MemoryOp::CopyNonoverlapping,
            Self::WriteBytes => MemoryOp::WriteBytes,
            Self::TypedSwapNonoverlapping => MemoryOp::SwapNonoverlapping,
            _ => return None,
        })
    }

    pub(in crate::names) fn claim(self, claimed: &mut [u64; Self::CLAIM_WORDS]) -> bool {
        let index = self as usize;
        let word = &mut claimed[index / 64];
        let bit = 1 << (index % 64);
        let new = *word & bit == 0;
        *word |= bit;
        new
    }

    pub(in crate::names) fn transmute(self) -> bool {
        matches!(self, Self::Transmute | Self::TransmuteUnchecked)
    }

    pub(in crate::names) fn type_parameters(self) -> usize {
        if self.float_math().is_some() {
            return 0;
        }
        if let Some(operation) = self.atomic() {
            return operation.type_parameters();
        }
        match self {
            Self::Abort
            | Self::ColdPath
            | Self::UbChecks
            | Self::CallerLocation
            | Self::Breakpoint
            | Self::Unreachable
            | Self::Assume
            | Self::CompareBytes
            | Self::OverflowChecks
            | Self::ConstAllocate
            | Self::ConstDeallocate
            | Self::ConstMakeGlobal
            | Self::VtableSize
            | Self::VtableAlign
            | Self::TypeIdentityEq
            | Self::TypeIdentitySize
            | Self::TypeIdentityVariants
            | Self::TypeIdentityFields
            | Self::FieldActualIdentity
            | Self::TypeIdentityVtable
            | Self::TypeIdentityField
            | Self::TypeInfo
            | Self::ReturnAddress
            | Self::VaCopy
            | Self::VaEnd => 0,
            Self::Transmute
            | Self::TransmuteUnchecked
            | Self::PtrMetadata
            | Self::Offset
            | Self::FloatToIntUnchecked
            | Self::CarryingMulAdd
            | Self::UncheckedShl
            | Self::UncheckedShr
            | Self::ContractCheckEnsures => 2,
            Self::SimdShuffle
            | Self::SimdGather
            | Self::SimdScatter
            | Self::SimdMaskedLoad
            | Self::SimdMaskedStore
            | Self::SliceGetUnchecked
            | Self::AggregateRawPtr
            | Self::Offload => 3,
            Self::ConstEvalSelect | Self::Autodiff => 4,
            operation
                if matches!(
                    operation.simd_reduction(),
                    Some(SimdReduction::Binary { .. } | SimdReduction::Extremum { .. })
                ) =>
            {
                2
            }
            operation
                if operation.scalable_vector()
                    || operation.simd_lane()
                    || operation.simd_conversion()
                    || operation.simd_comparison().is_some()
                    || operation.simd_mask()
                    || operation.simd_pointer() =>
            {
                2
            }
            _ => 1,
        }
    }

    pub(in crate::names) fn has_parameters(self) -> bool {
        self.type_parameters() != 0 || self.atomic().is_some()
    }

    pub(in crate::names) fn prefetch(self) -> bool {
        matches!(
            self,
            Self::PrefetchReadData
                | Self::PrefetchWriteData
                | Self::PrefetchReadInstruction
                | Self::PrefetchWriteInstruction
        )
    }

    pub(in crate::names) fn type_assertion(self) -> Option<TypeAssertion> {
        Some(match self {
            Self::AssertInhabited => TypeAssertion::Inhabited,
            Self::AssertZeroValid => TypeAssertion::Zero,
            Self::AssertUninitializedValid => TypeAssertion::Uninitialized,
            _ => return None,
        })
    }

    pub(in crate::names) fn scalar_pointer(self) -> bool {
        matches!(
            self,
            Self::Offset
                | Self::ArithOffset
                | Self::SliceGetUnchecked
                | Self::PtrMask
                | Self::PtrOffsetFrom
                | Self::PtrOffsetFromUnsigned
                | Self::PtrGuaranteedCmp
        )
    }

    pub(in crate::names) fn pointer_difference(self) -> bool {
        matches!(self, Self::PtrOffsetFrom | Self::PtrOffsetFromUnsigned)
    }

    pub(in crate::names) fn float_binary(self) -> Option<BinaryOp> {
        use SourceIntrinsic::{
            FloatAddAlgebraic, FloatAddFast, FloatDivAlgebraic, FloatDivFast, FloatMulAlgebraic,
            FloatMulFast, FloatRemAlgebraic, FloatRemFast, FloatSubAlgebraic, FloatSubFast,
        };
        Some(match self {
            FloatAddFast | FloatAddAlgebraic => BinaryOp::Add,
            FloatSubFast | FloatSubAlgebraic => BinaryOp::Sub,
            FloatMulFast | FloatMulAlgebraic => BinaryOp::Mul,
            FloatDivFast | FloatDivAlgebraic => BinaryOp::Div,
            FloatRemFast | FloatRemAlgebraic => BinaryOp::Rem,
            _ => return None,
        })
    }

    pub(in crate::names) fn float_unchecked(self) -> bool {
        matches!(
            self,
            Self::FloatAddFast
                | Self::FloatSubFast
                | Self::FloatMulFast
                | Self::FloatDivFast
                | Self::FloatRemFast
                | Self::FloatToIntUnchecked
        )
    }

    pub(in crate::names) fn volatile_memory(self) -> bool {
        matches!(
            self,
            Self::VolatileCopyNonoverlapping
                | Self::VolatileCopy
                | Self::VolatileFill
                | Self::VolatileLoad
                | Self::VolatileStore
                | Self::UnalignedVolatileLoad
                | Self::UnalignedVolatileStore
        )
    }

    pub(in crate::names) fn scalable_vector(self) -> bool {
        matches!(
            self,
            Self::SveTupleCreate2
                | Self::SveTupleCreate3
                | Self::SveTupleCreate4
                | Self::SveTupleGet
                | Self::SveTupleSet
        )
    }

    pub(in crate::names) fn simd_lane(self) -> bool {
        matches!(
            self,
            Self::SimdInsert
                | Self::SimdExtract
                | Self::SimdInsertDyn
                | Self::SimdExtractDyn
                | Self::SimdSplat
        )
    }

    pub(in crate::names) fn simd_immediate(self) -> Option<usize> {
        match self {
            Self::SimdInsert | Self::SimdExtract => Some(1),
            Self::SimdShuffle => Some(2),
            _ => None,
        }
    }

    pub(in crate::names) fn simd_conversion(self) -> bool {
        matches!(self, Self::SimdCast | Self::SimdAs)
    }

    pub(in crate::names) fn simd_mask(self) -> bool {
        matches!(
            self,
            Self::SimdBitmask | Self::SimdSelect | Self::SimdSelectBitmask
        )
    }

    pub(in crate::names) fn simd_pointer(self) -> bool {
        matches!(
            self,
            Self::SimdArithOffset
                | Self::SimdCastPtr
                | Self::SimdExposeProvenance
                | Self::SimdWithExposedProvenance
        )
    }

    pub(in crate::names) fn simd_memory(self) -> bool {
        matches!(self, Self::SimdGather | Self::SimdScatter) || self.simd_masked_memory()
    }

    pub(in crate::names) fn simd_masked_memory(self) -> bool {
        matches!(self, Self::SimdMaskedLoad | Self::SimdMaskedStore)
    }

    pub(in crate::names) fn simd_writes(self) -> bool {
        matches!(self, Self::SimdScatter | Self::SimdMaskedStore)
    }

    pub(in crate::names) fn simd_comparison(self) -> Option<BinaryOp> {
        Some(match self {
            Self::SimdEq => BinaryOp::Eq,
            Self::SimdNe => BinaryOp::Ne,
            Self::SimdLt => BinaryOp::Lt,
            Self::SimdLe => BinaryOp::Le,
            Self::SimdGt => BinaryOp::Gt,
            Self::SimdGe => BinaryOp::Ge,
            _ => return None,
        })
    }

    pub(in crate::names) fn simd_reduction(self) -> Option<SimdReduction> {
        use SimdReduction::{Binary, Extremum, Mask};
        Some(match self {
            Self::SimdReduceAddOrdered => Binary {
                operator: BinaryOp::Add,
                seeded: true,
            },
            Self::SimdReduceAddUnordered => Binary {
                operator: BinaryOp::Add,
                seeded: false,
            },
            Self::SimdReduceMulOrdered => Binary {
                operator: BinaryOp::Mul,
                seeded: true,
            },
            Self::SimdReduceMulUnordered => Binary {
                operator: BinaryOp::Mul,
                seeded: false,
            },
            Self::SimdReduceAll => Mask { all: true },
            Self::SimdReduceAny => Mask { all: false },
            Self::SimdReduceMin => Extremum { maximum: false },
            Self::SimdReduceMax => Extremum { maximum: true },
            Self::SimdReduceAnd => Binary {
                operator: BinaryOp::BitAnd,
                seeded: false,
            },
            Self::SimdReduceOr => Binary {
                operator: BinaryOp::BitOr,
                seeded: false,
            },
            Self::SimdReduceXor => Binary {
                operator: BinaryOp::BitXor,
                seeded: false,
            },
            _ => return None,
        })
    }

    pub(in crate::names) fn simd_arithmetic(self) -> Option<SimdArithmetic> {
        use SimdArithmetic::{
            Absolute, Binary, Bits, CarrylessMultiply, Extremum, Float, Funnel, Negate, Saturating,
        };
        Some(match self {
            Self::SimdAdd => Binary(BinaryOp::Add),
            Self::SimdSub => Binary(BinaryOp::Sub),
            Self::SimdMul => Binary(BinaryOp::Mul),
            Self::SimdDiv => Binary(BinaryOp::Div),
            Self::SimdRem => Binary(BinaryOp::Rem),
            Self::SimdShl => Binary(BinaryOp::Shl),
            Self::SimdShr => Binary(BinaryOp::Shr),
            Self::SimdFunnelShl => Funnel { left: true },
            Self::SimdFunnelShr => Funnel { left: false },
            Self::SimdCarrylessMul => CarrylessMultiply,
            Self::SimdAnd => Binary(BinaryOp::BitAnd),
            Self::SimdOr => Binary(BinaryOp::BitOr),
            Self::SimdXor => Binary(BinaryOp::BitXor),
            Self::SimdNeg => Negate,
            Self::SimdFabs => Absolute,
            Self::SimdMinimumNumberNsz => Extremum { maximum: false },
            Self::SimdMaximumNumberNsz => Extremum { maximum: true },
            Self::SimdSaturatingAdd => Saturating { add: true },
            Self::SimdSaturatingSub => Saturating { add: false },
            Self::SimdBswap => Bits(IntBits::SwapBytes),
            Self::SimdBitreverse => Bits(IntBits::Reverse),
            Self::SimdCtlz => Bits(IntBits::LeadingZeros),
            Self::SimdCtpop => Bits(IntBits::Population),
            Self::SimdCttz => Bits(IntBits::TrailingZeros),
            Self::SimdCeil => Float(FloatMath::Ceil),
            Self::SimdFloor => Float(FloatMath::Floor),
            Self::SimdRound => Float(FloatMath::Round),
            Self::SimdRoundTiesEven => Float(FloatMath::RoundEven),
            Self::SimdTrunc => Float(FloatMath::Trunc),
            Self::SimdFsqrt => Float(FloatMath::Sqrt),
            Self::SimdFma | Self::SimdRelaxedFma => Float(FloatMath::Fma),
            Self::SimdFsin => Float(FloatMath::Sin),
            Self::SimdFcos => Float(FloatMath::Cos),
            Self::SimdFexp => Float(FloatMath::Exp),
            Self::SimdFexp2 => Float(FloatMath::Exp2),
            Self::SimdFlog10 => Float(FloatMath::Log10),
            Self::SimdFlog2 => Float(FloatMath::Log2),
            Self::SimdFlog => Float(FloatMath::Log),
            _ => return None,
        })
    }

    pub(in crate::names) fn int_bits(self) -> Option<IntBits> {
        Some(match self {
            Self::LeadingZeros | Self::LeadingZerosNonzero => IntBits::LeadingZeros,
            Self::TrailingZeros | Self::TrailingZerosNonzero => IntBits::TrailingZeros,
            Self::CountOnes => IntBits::Population,
            Self::SwapBytes => IntBits::SwapBytes,
            Self::ReverseBits => IntBits::Reverse,
            _ => return None,
        })
    }

    pub(in crate::names) fn bit_count_requires_nonzero(self) -> bool {
        matches!(self, Self::LeadingZerosNonzero | Self::TrailingZerosNonzero)
    }

    pub(in crate::names) fn int_arithmetic(self) -> Option<(IntArithmetic, BinaryOp)> {
        use BinaryOp::{Add, Div, Mul, Rem, Shl, Shr, Sub};
        use IntArithmetic::{Exact, Overflowing, Saturating, Unchecked, Wrapping};
        Some(match self {
            Self::AddWithOverflow => (Overflowing, Add),
            Self::SubWithOverflow => (Overflowing, Sub),
            Self::MulWithOverflow => (Overflowing, Mul),
            Self::ExactDiv => (Exact, Div),
            Self::UncheckedDiv => (Unchecked, Div),
            Self::UncheckedRem => (Unchecked, Rem),
            Self::UncheckedShl => (Unchecked, Shl),
            Self::UncheckedShr => (Unchecked, Shr),
            Self::UncheckedAdd => (Unchecked, Add),
            Self::UncheckedSub => (Unchecked, Sub),
            Self::UncheckedMul => (Unchecked, Mul),
            Self::WrappingAdd => (Wrapping, Add),
            Self::WrappingSub => (Wrapping, Sub),
            Self::WrappingMul => (Wrapping, Mul),
            Self::SaturatingAdd => (Saturating, Add),
            Self::SaturatingSub => (Saturating, Sub),
            _ => return None,
        })
    }

    pub(in crate::names) fn const_callable(self) -> bool {
        if let Some((math, _)) = self.float_math() {
            return math.const_callable();
        }
        !matches!(
            self,
            Self::Abort
                | Self::Breakpoint
                | Self::RustcPeek
                | Self::PtrMask
                | Self::CatchUnwind
                | Self::WriteBoxViaMove
                | Self::SimdCarrylessMul
                | Self::SimdReduceAddUnordered
                | Self::SimdReduceMulUnordered
                | Self::SimdExposeProvenance
                | Self::VtableSize
                | Self::VtableAlign
                | Self::ReturnAddress
        ) && !self.scalable_vector()
            && self.atomic().is_none()
            && !self.volatile_memory()
            && !self
                .memory()
                .is_some_and(crate::names::external::MemoryOp::runtime_only)
            && !self.float_unchecked()
            && !matches!(self.simd_arithmetic(), Some(SimdArithmetic::Float(operation)) if !operation.const_callable())
    }

    pub(in crate::names) fn direct(self) -> bool {
        !matches!(
            self,
            Self::ColdPath
                | Self::SelectUnpredictable
                | Self::UbChecks
                | Self::Assume
                | Self::DisjointBitOr
                | Self::CarryingMulAdd
                | Self::UncheckedFunnelShl
                | Self::UncheckedFunnelShr
                | Self::CarrylessMul
                | Self::IsValStaticallyKnown
                | Self::ContractCheckRequires
                | Self::ContractCheckEnsures
                | Self::TypeIdentityEq
                | Self::TypeIdentitySize
                | Self::TypeIdentityVariants
                | Self::TypeIdentityFields
                | Self::FieldActualIdentity
                | Self::TypeIdentityVtable
                | Self::TypeIdentityField
                | Self::TypeInfo
                | Self::ReturnAddress
                | Self::VaCopy
                | Self::VaEnd
        ) && !self.prefetch()
    }

    pub(in crate::names) fn overrides_body(self) -> bool {
        matches!(
            self,
            Self::PtrGuaranteedCmp
                | Self::RotateLeft
                | Self::RotateRight
                | Self::TypedSwapNonoverlapping
                | Self::OverflowChecks
                | Self::ConstAllocate
                | Self::ConstDeallocate
                | Self::ConstMakeGlobal
        ) || self.float_math().is_some_and(|(operation, _)| {
            matches!(operation.bits(), Some(FloatBits::Extremum { .. }))
        })
    }

    pub(in crate::names) fn declaration_const(self) -> bool {
        self.const_callable() && (!self.requires_const_evaluation() || self == Self::TypeName)
    }

    pub(in crate::names) fn requires_const_evaluation(self) -> bool {
        matches!(
            self,
            Self::TypeName
                | Self::TypeIdentity
                | Self::TypeIdentitySize
                | Self::TypeIdentityVariants
                | Self::TypeIdentityFields
                | Self::FieldActualIdentity
                | Self::TypeIdentityVtable
                | Self::TypeIdentityField
        )
    }

    pub(in crate::names) fn eval_intrinsic(self) -> bool {
        self.direct()
            || self.requires_const_evaluation()
            || matches!(self, Self::TypeIdentityEq | Self::TypeInfo)
    }

    pub(in crate::names) fn unavailable_backend(self) -> Option<&'static str> {
        Some(match self {
            Self::Autodiff => "autodiff requires a backend with Enzyme support",
            Self::Offload => "offload requires a backend with GPU offloading support",
            _ => return None,
        })
    }

    pub(in crate::names) fn layout_query(self) -> bool {
        matches!(
            self,
            Self::SizeOf | Self::AlignOf | Self::SizeOfVal | Self::AlignOfVal | Self::VariantCount
        )
    }

    pub(in crate::names) fn binding_role(self) -> Option<Role> {
        Some(match self {
            Self::OffsetOf => Role::OffsetOf,
            Self::ContractCheckRequires => Role::ContractCheckRequires,
            Self::ContractCheckEnsures => Role::ContractCheckEnsures,
            _ => return None,
        })
    }
}

impl Graph {
    pub(in crate::names) fn source_intrinsic(&self, def: DefId) -> Option<SourceIntrinsic> {
        let index = self
            .source_intrinsics
            .binary_search_by_key(&def, |&(def, _)| def)
            .ok()?;
        Some(self.source_intrinsics[index].1)
    }

    pub(in crate::names) fn is_source_transmute(&self, def: DefId) -> bool {
        self.source_intrinsic(def) == Some(SourceIntrinsic::Transmute)
    }

    pub(in crate::names) fn install_intrinsic_metadata(
        &mut self,
        artifact: &super::super::metadata::Artifact,
    ) -> WireResult<()> {
        let mut operations = [0; SourceIntrinsic::CLAIM_WORDS];
        for &ordinal in artifact.source_intrinsics() {
            let def = artifact.def(ordinal as usize);
            let declaration = self.def(def);
            let operation = SourceIntrinsic::named(self.names.get(declaration.name))
                .filter(|&operation| {
                    declaration.kind == Kind::Function
                        && operation
                            .binding_role()
                            .is_none_or(|role| artifact.has_source_role(role, ordinal))
                        && (artifact.is_source_provider()
                            || operation == SourceIntrinsic::WriteBoxViaMove)
                })
                .ok_or("invalid metadata intrinsic declaration")?;
            if !operation.claim(&mut operations) {
                return Err("duplicate metadata source intrinsic");
            }
            self.source_intrinsics.push((def, operation));
        }
        Ok(())
    }
}
