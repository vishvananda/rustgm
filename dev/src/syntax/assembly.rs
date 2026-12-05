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
    ATT_SYNTAX, NOMEM, NORETURN, NOSTACK, PRESERVES_FLAGS, PURE, RAW, READONLY,
};
pub(crate) const CLOBBER_SYSV: u16 = 1 << 8;
pub(crate) const CLOBBER_WIN64: u16 = 1 << 9;
pub(crate) const CLOBBER_ABIS: u16 = CLOBBER_SYSV | CLOBBER_WIN64;
pub(crate) const MAY_UNWIND: u16 = 1 << 10;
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
    /// `ymm_reg`, which needs `avx`. Only typing admits it; the initial
    /// assembly profile rejects it before lowering or export.
    Ymm,
    /// `zmm_reg`, which needs `avx512f`. Only typing admits it; the initial
    /// assembly profile rejects it before lowering or export.
    Zmm,
    /// `kreg`, an AVX-512 mask register, which needs `avx512f`, and
    /// `avx512bw` for 32- and 64-bit operands. Only typing admits it.
    Kreg,
    Explicit {
        base: u8,
        bytes: u8,
        xmm: bool,
    },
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
    if let Some(n) = name
        .strip_prefix("xmm")
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|&n| n < 16)
    {
        return Ok(Register::Explicit {
            base: n,
            bytes: 16,
            xmm: true,
        });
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
    Err("assembly explicit register is reserved or not implemented")
}
