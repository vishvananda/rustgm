//! The scalar and 16-byte vector subset of the pinned shared `LowIR` contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Void,
    I1,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    I128,
    F32,
    F64,
    Ptr,
    /// Sixteen bytes without lanes of their own: each `vector` operation
    /// states how it reads them.
    V128,
}
impl Type {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Void => "void",
            Self::I1 => "i1",
            Self::I8 => "i8",
            Self::U8 => "u8",
            Self::I16 => "i16",
            Self::U16 => "u16",
            Self::I32 => "i32",
            Self::U32 => "u32",
            Self::I64 => "i64",
            Self::I128 => "i128",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::Ptr => "ptr",
            Self::V128 => "v128",
        }
    }
    /// Storage width; a boolean occupies a byte containing zero or one.
    #[must_use]
    pub const fn bits(self) -> u32 {
        match self {
            Self::Void => 0,
            Self::I1 | Self::I8 | Self::U8 => 8,
            Self::I16 | Self::U16 => 16,
            Self::I32 | Self::U32 | Self::F32 => 32,
            Self::I64 | Self::F64 | Self::Ptr => 64,
            Self::I128 | Self::V128 => 128,
        }
    }
    #[must_use]
    pub const fn is_float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }
    #[must_use]
    pub const fn is_integer(self) -> bool {
        !matches!(
            self,
            Self::Void | Self::F32 | Self::F64 | Self::Ptr | Self::V128
        )
    }
}
/// The backend's SSE operations on `v128` values that lowering emits. Each
/// is the SSE instruction of its name with the first operand as the
/// destination; `vector` reads no memory and does not trap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vector {
    /// The bitwise and of all 128 bits.
    Pand,
    /// The bitwise or of all 128 bits.
    Por,
    /// Per byte: all ones where the two bytes are equal, else zero.
    Pcmpeqb,
    /// Per byte: all ones where the first is greater as a signed byte.
    Pcmpgtb,
    Pmaddwd,
    Pmaddubsw,
    Pmulhrsw,
    Psadbw,
    Pshufb,
    Psignb,
    Psignw,
    Psignd,
    Minps,
    Minpd,
    Minss,
    Minsd,
    Maxps,
    Maxpd,
    Maxss,
    Maxsd,
    Rcpss,
    Rsqrtss,
    Rcpps,
    Rsqrtps,
    Cmpps,
    Cmppd,
    Cmpss,
    Cmpsd,
    Dpps,
    Dppd,
    Insertps,
    Roundps,
    Roundpd,
    Roundss,
    Roundsd,
    Phminposuw,
    Ptestz,
    Ptestc,
    Ptestnzc,
    /// The `i32` whose low sixteen bits are the bytes' sign bits.
    Pmovmskb,
    /// The four 32-bit lanes chosen by the immediate's 2-bit fields.
    Pshufd,
    /// The `i32` in the low lane, the rest zero.
    FromI32,
}
/// How a `vector` operation reads its operands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VectorShape {
    /// One `v128` operand and result.
    Unary,
    /// Two `v128` operands.
    Binary,
    /// Two `v128` operands and a byte immediate.
    BinaryImmediate,
    /// One `v128` operand and a byte immediate.
    UnaryImmediate,
    /// One `v128` operand; the result is an `i32`.
    Mask,
    /// Two `v128` operands; the result is an `i32`.
    BinaryTest,
    /// One `i32` operand.
    FromScalar,
}
impl VectorShape {
    #[must_use]
    pub const fn takes_right(self) -> bool {
        matches!(
            self,
            Self::Binary | Self::BinaryImmediate | Self::BinaryTest
        )
    }

    #[must_use]
    pub const fn takes_immediate(self) -> bool {
        matches!(self, Self::BinaryImmediate | Self::UnaryImmediate)
    }
}
impl Vector {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Pand => "pand",
            Self::Por => "por",
            Self::Pcmpeqb => "pcmpeqb",
            Self::Pcmpgtb => "pcmpgtb",
            Self::Pmaddwd => "pmaddwd",
            Self::Pmaddubsw => "pmaddubsw",
            Self::Pmulhrsw => "pmulhrsw",
            Self::Psadbw => "psadbw",
            Self::Pshufb => "pshufb",
            Self::Psignb => "psignb",
            Self::Psignw => "psignw",
            Self::Psignd => "psignd",
            Self::Minps => "minps",
            Self::Minpd => "minpd",
            Self::Minss => "minss",
            Self::Minsd => "minsd",
            Self::Maxps => "maxps",
            Self::Maxpd => "maxpd",
            Self::Maxss => "maxss",
            Self::Maxsd => "maxsd",
            Self::Rcpss => "rcpss",
            Self::Rsqrtss => "rsqrtss",
            Self::Rcpps => "rcpps",
            Self::Rsqrtps => "rsqrtps",
            Self::Cmpps => "cmpps",
            Self::Cmppd => "cmppd",
            Self::Cmpss => "cmpss",
            Self::Cmpsd => "cmpsd",
            Self::Dpps => "dpps",
            Self::Dppd => "dppd",
            Self::Insertps => "insertps",
            Self::Roundps => "roundps",
            Self::Roundpd => "roundpd",
            Self::Roundss => "roundss",
            Self::Roundsd => "roundsd",
            Self::Phminposuw => "phminposuw",
            Self::Ptestz => "ptestz",
            Self::Ptestc => "ptestc",
            Self::Ptestnzc => "ptestnzc",
            Self::Pmovmskb => "pmovmskb",
            Self::Pshufd => "pshufd",
            Self::FromI32 => "fromi32",
        }
    }
    #[must_use]
    pub const fn shape(self) -> VectorShape {
        match self {
            Self::Pand
            | Self::Por
            | Self::Pcmpeqb
            | Self::Pcmpgtb
            | Self::Pmaddwd
            | Self::Pmaddubsw
            | Self::Pmulhrsw
            | Self::Psadbw
            | Self::Pshufb
            | Self::Psignb
            | Self::Psignw
            | Self::Psignd
            | Self::Minps
            | Self::Minpd
            | Self::Minss
            | Self::Minsd
            | Self::Maxps
            | Self::Maxpd
            | Self::Maxss
            | Self::Maxsd
            | Self::Rcpss
            | Self::Rsqrtss => VectorShape::Binary,
            Self::Cmpps
            | Self::Cmppd
            | Self::Cmpss
            | Self::Cmpsd
            | Self::Dpps
            | Self::Dppd
            | Self::Insertps
            | Self::Roundss
            | Self::Roundsd => VectorShape::BinaryImmediate,
            Self::Pshufd | Self::Roundps | Self::Roundpd => VectorShape::UnaryImmediate,
            Self::Phminposuw | Self::Rcpps | Self::Rsqrtps => VectorShape::Unary,
            Self::Pmovmskb => VectorShape::Mask,
            Self::Ptestz | Self::Ptestc | Self::Ptestnzc => VectorShape::BinaryTest,
            Self::FromI32 => VectorShape::FromScalar,
        }
    }
    /// The result type: a mask is an `i32`, every other result a `v128`.
    #[must_use]
    pub const fn result(self) -> Type {
        match self.shape() {
            VectorShape::Mask | VectorShape::BinaryTest => Type::I32,
            _ => Type::V128,
        }
    }
    /// The type of the first operand.
    #[must_use]
    pub const fn operand(self) -> Type {
        match self.shape() {
            VectorShape::FromScalar => Type::I32,
            _ => Type::V128,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Unary {
    Neg,
    BitNot,
    Not,
    Clz,
}
impl Unary {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Neg => "neg",
            Self::BitNot => "bitnot",
            Self::Not => "not",
            Self::Clz => "clz",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Udiv,
    Umod,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Ushr,
}
impl Binary {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Sub => "sub",
            Self::Mul => "mul",
            Self::Div => "div",
            Self::Mod => "mod",
            Self::Udiv => "udiv",
            Self::Umod => "umod",
            Self::And => "and",
            Self::Or => "or",
            Self::Xor => "xor",
            Self::Shl => "shl",
            Self::Shr => "shr",
            Self::Ushr => "ushr",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Predicate {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Ult,
    Ule,
    Ugt,
    Uge,
}
impl Predicate {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Ne => "ne",
            Self::Lt => "lt",
            Self::Le => "le",
            Self::Gt => "gt",
            Self::Ge => "ge",
            Self::Ult => "ult",
            Self::Ule => "ule",
            Self::Ugt => "ugt",
            Self::Uge => "uge",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Convert {
    Sext,
    Zext,
    Trunc,
    /// The producer proves the value is representable in the destination.
    TruncExact,
    Sitofp,
    Uitofp,
    Fptosi,
    Fptoui,
    Fpext,
    Fptrunc,
}
impl Convert {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sext => "sext",
            Self::Zext => "zext",
            Self::Trunc | Self::TruncExact => "trunc",
            Self::Sitofp => "sitofp",
            Self::Uitofp => "uitofp",
            Self::Fptosi => "fptosi",
            Self::Fptoui => "fptoui",
            Self::Fpext => "fpext",
            Self::Fptrunc => "fptrunc",
        }
    }
}
