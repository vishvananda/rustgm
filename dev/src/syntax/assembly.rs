//! Assembly syntax tags and option bits; neither register spelling nor options grant permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
    LateOut,
    InOut,
    InLateOut,
    Const,
    Sym,
    Label,
}
pub(crate) use crate::support::initial_assembly::{
    ATT_SYNTAX, CLOBBER_ABIS, CLOBBER_SYSV, CLOBBER_WIN64, MAY_UNWIND, NOMEM, NORETURN, NOSTACK,
    PRESERVES_FLAGS, PURE, RAW, READONLY,
};
pub(crate) const NAKED: u16 = 1 << 11;
pub(crate) const GLOBAL: u16 = 1 << 12;

pub(crate) fn origin_options<L>(ast: &super::ast::Syntax<L>, args: super::ast::List) -> u16 {
    ast.list(args)
        .last()
        .map_or(0, |&node| match ast.node(node).kind {
            super::ast::Kind::AssemblyOrigin(_, options) => options,
            _ => 0,
        })
}

/// The ABI names recognized by inline assembly on the configured Linux x86-64 target.
pub(crate) fn clobber_abi(name: &[u8]) -> Option<u16> {
    match name {
        b"C" | b"system" | b"sysv64" => Some(CLOBBER_SYSV),
        b"efiapi" | b"win64" => Some(CLOBBER_WIN64),
        _ => None,
    }
}

pub(crate) fn option(name: &str) -> Option<u16> {
    Some(match name {
        "pure" => PURE,
        "nomem" => NOMEM,
        "readonly" => READONLY,
        "preserves_flags" => PRESERVES_FLAGS,
        "noreturn" => NORETURN,
        "nostack" => NOSTACK,
        "att_syntax" => ATT_SYNTAX,
        "raw" => RAW,
        "may_unwind" => MAY_UNWIND,
        _ => return None,
    })
}
/// A checked architectural register class, independent of any runtime value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Register {
    General,
    Abcd,
    Byte,
    Xmm,
    /// `ymm_reg`, which needs `avx`.
    Ymm,
    /// `zmm_reg`, which needs `avx512f`.
    Zmm,
    /// `kreg`, an AVX-512 mask register, which needs `avx512f`, and
    /// `avx512bw` for 32- and 64-bit operands.
    Kreg,
    ExplicitMask(u8),
    Clobber(ClobberBank, Option<u8>),
    Explicit {
        base: u8,
        bytes: u8,
        xmm: bool,
    },
}
impl Register {
    pub(crate) const fn fixed_clobber(self) -> Option<(ClobberBank, u8)> {
        match self {
            Self::Clobber(
                bank @ (ClobberBank::X87 | ClobberBank::Mmx | ClobberBank::Tile),
                Some(number),
            ) => Some((bank, number)),
            _ => None,
        }
    }

    pub(crate) const fn class(self) -> Self {
        match self {
            Self::Explicit {
                bytes: 16,
                xmm: true,
                ..
            } => Self::Xmm,
            Self::Explicit {
                bytes: 32,
                xmm: true,
                ..
            } => Self::Ymm,
            Self::Explicit {
                bytes: 64,
                xmm: true,
                ..
            } => Self::Zmm,
            Self::Explicit {
                bytes: 1,
                xmm: false,
                ..
            } => Self::Byte,
            Self::Explicit { xmm: false, .. } => Self::General,
            Self::ExplicitMask(_) => Self::Kreg,
            _ => self,
        }
    }
    pub(crate) const fn physical(self) -> Option<PhysicalRegister> {
        match self {
            Self::Explicit {
                base, xmm: false, ..
            } => Some(PhysicalRegister::General(base)),
            Self::Explicit {
                base, xmm: true, ..
            } => Some(PhysicalRegister::Vector(base)),
            Self::ExplicitMask(number) => Some(PhysicalRegister::Mask(number)),
            Self::Clobber(bank, Some(number)) => Some(PhysicalRegister::Clobber(bank, number)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PhysicalRegister {
    General(u8),
    Vector(u8),
    Mask(u8),
    Clobber(ClobberBank, u8),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ClobberBank {
    X87,
    Mmx,
    Tile,
    MaskZero,
}

pub(crate) fn register(name: &str, explicit: bool) -> Result<Register, &'static str> {
    if !explicit {
        return match name {
            "reg" => Ok(Register::General),
            "reg_abcd" => Ok(Register::Abcd),
            "reg_byte" => Ok(Register::Byte),
            "xmm_reg" => Ok(Register::Xmm),
            "ymm_reg" => Ok(Register::Ymm),
            "zmm_reg" => Ok(Register::Zmm),
            "kreg" => Ok(Register::Kreg),
            "kreg0" => Ok(Register::Clobber(ClobberBank::MaskZero, None)),
            "x87_reg" => Ok(Register::Clobber(ClobberBank::X87, None)),
            "mmx_reg" => Ok(Register::Clobber(ClobberBank::Mmx, None)),
            "tmm_reg" => Ok(Register::Clobber(ClobberBank::Tile, None)),
            _ => Err("assembly register class is not implemented for this target"),
        };
    }
    for (base, aliases) in [
        (0, ["rax", "eax", "ax", "al"]),
        (1, ["rcx", "ecx", "cx", "cl"]),
        (2, ["rdx", "edx", "dx", "dl"]),
        (6, ["rsi", "esi", "si", "sil"]),
        (7, ["rdi", "edi", "di", "dil"]),
    ] {
        if let Some(index) = aliases.iter().position(|alias| *alias == name) {
            return Ok(Register::Explicit {
                base,
                bytes: [8, 4, 2, 1][index],
                xmm: false,
            });
        }
    }
    for (prefix, bytes) in [("xmm", 16), ("ymm", 32), ("zmm", 64)] {
        if let Some(base) = name
            .strip_prefix(prefix)
            .and_then(register_number)
            .filter(|&n| n < 32)
        {
            return Ok(Register::Explicit {
                base,
                bytes: if base < 16 { bytes } else { 64 },
                xmm: true,
            });
        }
    }
    if let Some(number) = name
        .strip_prefix('k')
        .and_then(register_number)
        .filter(|&n| n < 8)
    {
        return Ok(Register::ExplicitMask(number));
    }
    if let Some(number) = name.strip_prefix('r') {
        let (number, bytes) = match number.as_bytes().last() {
            Some(b'd') => (&number[..number.len() - 1], 4),
            Some(b'w') => (&number[..number.len() - 1], 2),
            Some(b'b') => (&number[..number.len() - 1], 1),
            _ => (number, 8),
        };
        if matches!(number, "8" | "9" | "10" | "11" | "12" | "13" | "14" | "15")
            && let Ok(base) = number.parse()
        {
            return Ok(Register::Explicit {
                base,
                bytes,
                xmm: false,
            });
        }
    }
    clobber_register(name).ok_or("assembly explicit register is reserved or not implemented")
}

fn clobber_register(name: &str) -> Option<Register> {
    if name == "st" {
        return Some(Register::Clobber(ClobberBank::X87, Some(0)));
    }
    let (bank, index) =
        if let Some(index) = name.strip_prefix("st(").and_then(|s| s.strip_suffix(')')) {
            (ClobberBank::X87, index)
        } else if let Some(index) = name.strip_prefix("mm") {
            (ClobberBank::Mmx, index)
        } else {
            (ClobberBank::Tile, name.strip_prefix("tmm")?)
        };
    let number = register_number(index).filter(|&number| number < 8)?;
    Some(Register::Clobber(bank, Some(number)))
}

fn register_number(spelling: &str) -> Option<u8> {
    if spelling.is_empty()
        || (spelling.len() != 1 && spelling.starts_with('0'))
        || !spelling.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    spelling.parse().ok()
}
