use super::TypedCrate;
use super::layout::simd::fixed_vector;
use super::store::{Primitive, Shape, TypeId, UNIT};
use crate::literal::number::{FloatType, IntType};

#[derive(Clone, Copy)]
pub(super) enum OperandType {
    Vector { lanes: u8, bits: u8, float: bool },
    Address(Primitive, bool),
    Flag,
    Mask(IntType),
    MaskPair(IntType),
    IntegerPair(IntType, IntType),
    Integer(IntType),
    Float(FloatType),
    Immediate(Immediate),
    Unit,
}

#[derive(Clone, Copy)]
pub(super) enum Immediate {
    Byte,
    RoundMode,
    RoundControl,
    CurrentRounding,
    Predicate,
    Rounding,
    Sae,
    MantissaSae,
    Scale,
    I8Scale,
    I8Byte,
    U8Byte,
    I8Predicate,
    U8Predicate,
    Bit,
    Locality,
}

impl Immediate {
    pub(super) fn checked(self, bits: u128) -> Option<u8> {
        if matches!(self, Self::I8Byte) {
            // The signed byte may be sign-extended by constant evaluation.
            return Some(bits.to_le_bytes()[0]);
        }
        let value = u8::try_from(bits).ok()?;
        let valid = match self {
            Self::Byte | Self::I8Byte | Self::U8Byte => true,
            Self::RoundMode => value <= 4,
            Self::RoundControl => matches!(value, 0..=4 | 8..=12),
            Self::CurrentRounding => value == 4,
            Self::Predicate | Self::I8Predicate | Self::U8Predicate => value < 32,
            Self::Rounding => matches!(value, 4 | 8..=11),
            Self::Sae => matches!(value, 4 | 8),
            Self::MantissaSae => matches!(value, 4 | 8 | 12),
            Self::Scale | Self::I8Scale => matches!(value, 1 | 2 | 4 | 8),
            Self::Bit => value <= 1,
            Self::Locality => value <= 3,
        };
        valid.then_some(value)
    }

    fn ty(self) -> IntType {
        match self {
            Self::I8Scale | Self::I8Byte | Self::I8Predicate => IntType::I8,
            Self::U8Byte | Self::U8Predicate => IntType::U8,
            _ => IntType::I32,
        }
    }
}

impl OperandType {
    fn matches(self, crate_data: &TypedCrate, ty: TypeId) -> bool {
        let types = &crate_data.types;
        match self {
            Self::Vector { lanes, bits, float } => {
                let Ok(vector) = fixed_vector(types, &crate_data.aggregates, ty) else {
                    return false;
                };
                vector.count == u32::from(lanes)
                    && vector.width * 8 == u32::from(bits)
                    && match types.get(vector.lane) {
                        Shape::Primitive(Primitive::Float(_)) => float,
                        Shape::Primitive(Primitive::Integer(_)) => !float,
                        _ => false,
                    }
            }
            Self::Address(element, write) => {
                matches!(types.get(ty), Shape::Pointer(mutable, pointee)
                    if mutable == write && pointee == element.ty())
            }
            Self::Flag => ty == Primitive::Integer(IntType::I32).ty(),
            Self::Immediate(kind) => ty == Primitive::Integer(kind.ty()).ty(),
            Self::Mask(kind) | Self::Integer(kind) => ty == Primitive::Integer(kind).ty(),
            Self::IntegerPair(first, second) => matches!(types.get(ty), Shape::Tuple(fields)
                if types.lists.get(fields) == [Primitive::Integer(first).ty(), Primitive::Integer(second).ty()]),
            Self::MaskPair(kind) => matches!(types.get(ty), Shape::Tuple(fields)
                if types.lists.get(fields) == [Primitive::Integer(kind).ty(); 2]),
            Self::Float(kind) => ty == Primitive::Float(kind).ty(),
            Self::Unit => ty == UNIT,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Encoding {
    Assembly(&'static str),
    VectorClear(&'static str),
    PackedTest(u8),
    Fixed(Fixed),
    Prefetch,
    Encoded(MachineEncoding),
}

#[derive(Clone, Copy)]
pub(super) struct MachineEncoding {
    pub(super) format: OpcodeFormat,
    pub(super) map: u8,
    pub(super) prefix: u8,
    pub(super) opcode: u8,
    pub(super) length: u8,
    pub(super) tied: Option<u8>,
    pub(super) vvvv: Option<u8>,
    pub(super) rm: u8,
    pub(super) mask: Option<(u8, bool)>,
    pub(super) reversed_modrm: bool,
    pub(super) memory: MemoryOperand,
    pub(super) fp_environment: bool,
    pub(super) flags: bool,
}

#[derive(Clone, Copy)]
pub(super) enum OpcodeFormat {
    Evex,
    Vex,
    Legacy,
    LegacyCompare,
    LegacyStatus(Condition),
}

#[derive(Clone, Copy)]
pub(super) enum Condition {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Copy)]
pub(super) enum MemoryOperand {
    None,
    Read,
    Store(u8),
    Gather(u8),
    Scatter { base: u8, index: u8 },
}

impl MachineEncoding {
    const fn new(map: u8, prefix: u8, opcode: u8, length: u8, rm: u8) -> Self {
        Self {
            format: OpcodeFormat::Evex,
            map,
            prefix,
            opcode,
            length,
            tied: None,
            vvvv: None,
            rm,
            mask: None,
            reversed_modrm: false,
            memory: MemoryOperand::None,
            fp_environment: false,
            flags: false,
        }
    }

    const fn binary(self, vvvv: u8) -> Self {
        Self {
            vvvv: Some(vvvv),
            ..self
        }
    }

    const fn tied(self, operand: u8) -> Self {
        Self {
            tied: Some(operand),
            ..self
        }
    }

    const fn masked(self, operand: u8, zero: bool) -> Self {
        Self {
            mask: Some((operand, zero)),
            ..self
        }
    }

    const fn floating(self) -> Self {
        Self {
            fp_environment: true,
            ..self
        }
    }

    const fn reverse_modrm(self) -> Self {
        Self {
            reversed_modrm: true,
            ..self
        }
    }

    const fn memory(self, memory: MemoryOperand) -> Self {
        Self { memory, ..self }
    }

    const fn format(self, format: OpcodeFormat) -> Self {
        Self { format, ..self }
    }

    const fn flags(self) -> Self {
        Self {
            flags: true,
            ..self
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Instruction {
    pub(super) inputs: &'static [OperandType],
    pub(super) result: OperandType,
    pub(super) encoding: Encoding,
}

impl Instruction {
    pub(super) fn has_immediate(self) -> bool {
        self.inputs
            .iter()
            .any(|kind| matches!(kind, OperandType::Immediate(_)))
    }

    pub(super) fn matches(self, typed: &TypedCrate, inputs: &[TypeId], result: TypeId) -> bool {
        self.inputs.len() == inputs.len()
            && self
                .inputs
                .iter()
                .zip(inputs)
                .all(|(&kind, &ty)| kind.matches(typed, ty))
            && self.result.matches(typed, result)
    }
}

macro_rules! operation_table {
    ($variant:path; $($op:ident: $name:literal, [$($input:ident),*], $result:ident, $encoding:expr;)+) => {
        #[derive(Clone, Copy, Eq, Hash, PartialEq)]
        pub(in crate::names::types) enum Operation {
            $($op,)+
        }

        impl Operation {
            pub(super) fn named(name: &str) -> Option<Self> {
                match name {
                    $(concat!("llvm.x86.", $name) => Some(Self::$op),)+
                    _ => None,
                }
            }

            pub(super) fn name(self) -> &'static str {
                match self {
                    $(Self::$op => $name,)+
                }
            }

            pub(super) fn instruction(self) -> Instruction {
                match self {
                    $(Self::$op => Instruction {
                        inputs: &[$($input),*],
                        result: $result,
                        encoding: $variant($encoding),
                    },)+
                }
            }
        }
    };
}

mod conversions;
mod fixed;
mod floating;
pub(super) use fixed::Fixed;
mod packed;
mod vector;

const BYTE16: OperandType = vector(16, 8, false);
const BYTE64: OperandType = vector(64, 8, false);
const BYTE32: OperandType = vector(32, 8, false);
const WORD16: OperandType = vector(16, 16, false);
const WORD8: OperandType = vector(8, 16, false);
const WORD32: OperandType = vector(32, 16, false);
const DWORD4: OperandType = vector(4, 32, false);
const DWORD16: OperandType = vector(16, 32, false);
const DWORD8: OperandType = vector(8, 32, false);
const QWORD2: OperandType = vector(2, 64, false);
const QWORD8: OperandType = vector(8, 64, false);
const QWORD4: OperandType = vector(4, 64, false);
const FLOAT4: OperandType = vector(4, 32, true);
const FLOAT8: OperandType = vector(8, 32, true);
const FLOAT16: OperandType = vector(16, 32, true);
const DOUBLE2: OperandType = vector(2, 64, true);
const DOUBLE8: OperandType = vector(8, 64, true);
const DOUBLE4: OperandType = vector(4, 64, true);
const BYTE_ADDRESS: OperandType = OperandType::Address(Primitive::Integer(IntType::I8), false);
const BYTE_DEST: OperandType = OperandType::Address(Primitive::Integer(IntType::I8), true);

const fn vector(lanes: u8, bits: u8, float: bool) -> OperandType {
    OperandType::Vector { lanes, bits, float }
}

macro_rules! instructions {
    ($($op:ident, $name:literal, [$($input:expr),*], $result:expr, $encoding:expr;)+) => {
        #[derive(Clone, Copy, Eq, Hash, PartialEq)]
        pub(super) enum Operation {
            $($op,)+
            Floating(floating::Operation),
            Conversion(conversions::Operation),
            Packed(packed::Operation),
            Vector(vector::Operation),
            Fixed(fixed::Operation),
            Prefetch,
        }

        impl Operation {
            pub(super) fn named(name: &str) -> Option<Self> {
                match name {
                    $(concat!("llvm.x86.", $name) => Some(Self::$op),)+
                    "llvm.prefetch.p0" => Some(Self::Prefetch),
                    _ => floating::Operation::named(name)
                        .map(Self::Floating)
                        .or_else(|| conversions::Operation::named(name).map(Self::Conversion))
                        .or_else(|| packed::Operation::named(name).map(Self::Packed))
                        .or_else(|| vector::Operation::named(name).map(Self::Vector))
                        .or_else(|| fixed::Operation::named(name).map(Self::Fixed)),
                }
            }

            pub(super) fn name(self) -> &'static str {
                match self {
                    $(Self::$op => $name,)+
                    Self::Floating(op) => op.name(),
                    Self::Conversion(op) => op.name(),
                    Self::Packed(op) => op.name(),
                    Self::Vector(op) => op.name(),
                    Self::Fixed(op) => op.name(),
                    Self::Prefetch => "prefetch",
                }
            }

            pub(super) fn instruction(self) -> Instruction {
                match self {
                    $(Self::$op => Instruction {
                        inputs: &[$($input),*],
                        result: $result,
                        encoding: $encoding,
                    },)+
                    Self::Floating(op) => op.instruction(),
                    Self::Conversion(op) => op.instruction(),
                    Self::Packed(op) => op.instruction(),
                    Self::Vector(op) => op.instruction(),
                    Self::Fixed(op) => op.instruction(),
                    Self::Prefetch => Instruction {
                        inputs: &[
                            BYTE_ADDRESS,
                            OperandType::Immediate(Immediate::Bit),
                            OperandType::Immediate(Immediate::Locality),
                            OperandType::Immediate(Immediate::Bit),
                        ],
                        result: OperandType::Unit,
                        encoding: Encoding::Prefetch,
                    },
                }
            }
        }
    }
}

macro_rules! test {
    ($test:literal, $select:literal) => {
        Assembly(concat!($test, " {0}, {1}\n", $select, " {2}"))
    };
}

macro_rules! binary {
    ($mnemonic:literal) => {
        Assembly(concat!($mnemonic, " {2}, {0}, {1}"))
    };
}

use Encoding::{Assembly, Encoded, PackedTest, VectorClear};

instructions! {
    TestZPs256, "avx.vtestz.ps.256", [FLOAT8, FLOAT8], OperandType::Flag, test!("vtestps", "setz");
    TestCPs256, "avx.vtestc.ps.256", [FLOAT8, FLOAT8], OperandType::Flag, test!("vtestps", "setc");
    TestNZCPs256, "avx.vtestnzc.ps.256", [FLOAT8, FLOAT8], OperandType::Flag, test!("vtestps", "seta");
    TestNZCPs128, "avx.vtestnzc.ps", [FLOAT4, FLOAT4], OperandType::Flag, test!("vtestps", "seta");
    TestZPd256, "avx.vtestz.pd.256", [DOUBLE4, DOUBLE4], OperandType::Flag, test!("vtestpd", "setz");
    TestCPd256, "avx.vtestc.pd.256", [DOUBLE4, DOUBLE4], OperandType::Flag, test!("vtestpd", "setc");
    TestNZCPd256, "avx.vtestnzc.pd.256", [DOUBLE4, DOUBLE4], OperandType::Flag, test!("vtestpd", "seta");
    TestNZCPd128, "avx.vtestnzc.pd", [DOUBLE2, DOUBLE2], OperandType::Flag, test!("vtestpd", "seta");
    PackedTestNZC, "avx.ptestnzc.256", [QWORD4, QWORD4], OperandType::Flag, PackedTest(32);
    PackedTestNZC128, "sse41.ptestnzc", [QWORD2, QWORD2], OperandType::Flag, PackedTest(16);
    // The pinned assembler supports VMOVDQU for the unaligned 32-byte load.
    LoadUnaligned, "avx.ldu.dq.256", [BYTE_ADDRESS], BYTE32, Assembly("vmovdqu {1}, [{0}]");
    ZeroAll, "avx.vzeroall", [], OperandType::Unit, VectorClear("vzeroall");
    ZeroUpper, "avx.vzeroupper", [], OperandType::Unit, VectorClear("vzeroupper");
    LoadMxcsr, "sse.ldmxcsr", [BYTE_ADDRESS], OperandType::Unit, Assembly("ldmxcsr [{0}]");
    StoreMxcsr, "sse.stmxcsr", [BYTE_DEST], OperandType::Unit, Assembly("stmxcsr [{0}]");

    MultiplyAddWords, "avx2.pmadd.wd", [WORD16, WORD16], DWORD8, binary!("vpmaddwd");
    MultiplyAddBytes, "avx2.pmadd.ub.sw", [BYTE32, BYTE32], WORD16, binary!("vpmaddubsw");
    MultiplyHighRound, "avx2.pmul.hr.sw", [WORD16, WORD16], WORD16, binary!("vpmulhrsw");
    SumDifferences, "avx2.psad.bw", [BYTE32, BYTE32], QWORD4, binary!("vpsadbw");
    SignBytes, "avx2.psign.b", [BYTE32, BYTE32], BYTE32, binary!("vpsignb");
    SignWords, "avx2.psign.w", [WORD16, WORD16], WORD16, binary!("vpsignw");
    SignDwords, "avx2.psign.d", [DWORD8, DWORD8], DWORD8, binary!("vpsignd");

    BfloatPair128, "avx512bf16.cvtne2ps2bf16.128", [FLOAT4, FLOAT4], WORD8, Encoded(MachineEncoding::new(2, 3, 0x72, 0, 1).binary(0));
    BfloatPair256, "avx512bf16.cvtne2ps2bf16.256", [FLOAT8, FLOAT8], WORD16, Encoded(MachineEncoding::new(2, 3, 0x72, 1, 1).binary(0));
    BfloatPair512, "avx512bf16.cvtne2ps2bf16.512", [FLOAT16, FLOAT16], WORD32, Encoded(MachineEncoding::new(2, 3, 0x72, 2, 1).binary(0));
    BfloatMasked128, "avx512bf16.mask.cvtneps2bf16.128", [FLOAT4, WORD8, OperandType::Mask(IntType::U8)], WORD8, Encoded(MachineEncoding::new(2, 2, 0x72, 0, 0).tied(1).masked(2, false));
    BfloatConvert256, "avx512bf16.cvtneps2bf16.256", [FLOAT8], WORD8, Encoded(MachineEncoding::new(2, 2, 0x72, 1, 0));
    BfloatConvert512, "avx512bf16.cvtneps2bf16.512", [FLOAT16], WORD16, Encoded(MachineEncoding::new(2, 2, 0x72, 2, 0));
    BfloatDot128, "avx512bf16.dpbf16ps.128", [FLOAT4, WORD8, WORD8], FLOAT4, Encoded(MachineEncoding::new(2, 2, 0x52, 0, 2).binary(1).tied(0));
    BfloatDot256, "avx512bf16.dpbf16ps.256", [FLOAT8, WORD16, WORD16], FLOAT8, Encoded(MachineEncoding::new(2, 2, 0x52, 1, 2).binary(1).tied(0));
    BfloatDot512, "avx512bf16.dpbf16ps.512", [FLOAT16, WORD32, WORD32], FLOAT16, Encoded(MachineEncoding::new(2, 2, 0x52, 2, 2).binary(1).tied(0));

    BitShuffle128, "avx512.vpshufbitqmb.128", [BYTE16, BYTE16], OperandType::Mask(IntType::U16), Encoded(MachineEncoding::new(2, 1, 0x8f, 0, 1).binary(0));
    BitShuffle256, "avx512.vpshufbitqmb.256", [BYTE32, BYTE32], OperandType::Mask(IntType::U32), Encoded(MachineEncoding::new(2, 1, 0x8f, 1, 1).binary(0));
    BitShuffle512, "avx512.vpshufbitqmb.512", [BYTE64, BYTE64], OperandType::Mask(IntType::U64), Encoded(MachineEncoding::new(2, 1, 0x8f, 2, 1).binary(0));
}
