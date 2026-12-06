//! The initial inline assembly profile: the eight option bits and the one
//! table of texts for every form outside the profile. Syntax, native
//! lowering, version-thirteen source export and every version-thirteen reader
//! name a refused form by the same text, in the same order, so they can never
//! disagree about a form or about which of two forms is refused first.
pub const PURE: u16 = 1;
pub const NOMEM: u16 = 2;
pub const READONLY: u16 = 4;
pub const PRESERVES_FLAGS: u16 = 8;
pub const NORETURN: u16 = 16;
pub const NOSTACK: u16 = 32;
pub const ATT_SYNTAX: u16 = 64;
pub const RAW: u16 = 128;
/// Every option bit in the original assembly profile.
pub const KNOWN: u16 = 0xff;
pub const CLOBBER_SYSV: u16 = 1 << 8;
pub const CLOBBER_WIN64: u16 = 1 << 9;
pub const CLOBBER_ABIS: u16 = CLOBBER_SYSV | CLOBBER_WIN64;
pub(crate) const MAY_UNWIND: u16 = 1 << 10;

/// The defined options outside the profile, reported in bit order before any
/// operand.
pub const OPTIONS: [(u16, &str); 6] = [
    (
        PURE,
        "inline assembly pure option is outside the initial assembly profile",
    ),
    (
        NOMEM,
        "inline assembly nomem option is outside the initial assembly profile",
    ),
    (
        READONLY,
        "inline assembly readonly option is outside the initial assembly profile",
    ),
    (
        NORETURN,
        "inline assembly noreturn option is outside the initial assembly profile",
    ),
    (
        ATT_SYNTAX,
        "inline assembly att_syntax option is outside the initial assembly profile",
    ),
    (
        RAW,
        "inline assembly raw option is outside the initial assembly profile",
    ),
];
pub const OUTPUT: &str = "inline assembly output operand is outside the initial assembly profile";
pub const GENERAL: &str =
    "inline assembly reg input other than a raw pointer is outside the initial assembly profile";
pub const ABCD: &str = "inline assembly reg_abcd operand is outside the initial assembly profile";
pub const BYTE: &str = "inline assembly reg_byte operand is outside the initial assembly profile";
pub const EXPLICIT: &str =
    "inline assembly explicit register operand is outside the initial assembly profile";
pub const XMM: &str = "inline assembly xmm_reg input other than a 128-bit vector is outside the initial assembly profile";
pub const YMM: &str = "inline assembly ymm_reg operand is outside the initial assembly profile";
pub const ZMM: &str = "inline assembly zmm_reg operand is outside the initial assembly profile";
pub const KREG: &str = "inline assembly kreg operand is outside the initial assembly profile";
pub(crate) const TIED_TYPE: &str =
    "assembly tied input and output must have the same type or be same-size integers or pointers";
pub(crate) const FIXED_TYPE: &str =
    "assembly fixed register width differs from its integer operand";
pub const CONST_OPERAND: &str = "assembly const operand is outside this source profile";
pub const SYM_OPERAND: &str = "assembly sym operand is outside this source profile";
pub const LABEL_OPERAND: &str = "assembly label operand is outside this source profile";
pub const MODIFIER: &str =
    "inline assembly template modifier is outside the initial assembly profile";
pub const GPR_VIEWS: &[u8] = b"lxer";
pub const ABCD_VIEWS: &[u8] = b"lhxer";
pub const VECTOR_VIEWS: &[u8] = b"xyz";
/// The original profile refuses `/* */` and `//` after checking the modifiers.
pub const COMMENT: &str =
    "inline assembly comments other than # are outside the initial assembly profile";
/// B1's constant-context text, shared by the local checker and every reader.
pub const CONSTANT: &str = "inline assembly is not permitted in constant contexts";

/// The first defined option outside the profile, in bit order.
///
/// # Errors
/// Returns that option's profile text.
pub fn option(options: u16) -> Result<(), &'static str> {
    match OPTIONS.iter().find(|&&(bit, _)| options & bit != 0) {
        Some(&(_, form)) => Err(form),
        None => Ok(()),
    }
}

/// The extended profile preserves memory effects, raw templates, AT&T syntax
/// and terminating invocations.
/// Other options retain their original diagnostic order.
/// # Errors
/// Returns the first option outside the flags extension.
pub fn flags_option(options: u16) -> Result<(), &'static str> {
    option(options & !(PURE | NOMEM | READONLY | ATT_SYNTAX | RAW | NORETURN))
}

/// Validate the options of an assembly row under its source artifact profile.
/// # Errors
/// Refuses unassigned bits and options outside the selected profile.
pub fn source_options(options: u16, extended: bool) -> Result<(), &'static str> {
    let admitted = if extended {
        KNOWN | CLOBBER_ABIS | MAY_UNWIND
    } else {
        KNOWN
    };
    if options & !admitted != 0 {
        return Err("unknown source assembly option");
    }
    if extended {
        flags_option(options)
    } else {
        option(options)
    }
}

/// Check the memory and output promises of an admitted extended instruction.
/// # Errors
/// Refuses incompatible memory options and a pure instruction without a real
/// result or a memory contract that permits repeated evaluation.
pub fn effects(options: u16, output: bool) -> Result<(), &'static str> {
    if options & NOMEM != 0 && options & READONLY != 0 {
        return Err("source assembly options are incompatible");
    }
    if options & PURE != 0
        && (options & (NOMEM | READONLY) == 0 || options & NORETURN != 0 || !output)
    {
        return Err("pure assembly requires real outputs and nomem or readonly, without noreturn");
    }
    Ok(())
}

/// The fixed register aliases carried by the version-fourteen extension.
/// # Errors
/// Refuses reserved registers and invalid widths for the selected bank.
pub fn fixed_register(base: u8, bytes: u8, xmm: bool) -> Result<(), &'static str> {
    let valid = if xmm {
        base < 16 && matches!(bytes, 16 | 32 | 64) || base < 32 && bytes == 64
    } else {
        matches!(base, 0..=2 | 6..=15) && matches!(bytes, 1 | 2 | 4 | 8)
    };
    if valid {
        Ok(())
    } else {
        Err("source assembly fixed register is reserved or outside the profile")
    }
}

/// The physical mask bank permits k0 exclusively as a discarded clobber.
/// # Errors
/// Refuses an invalid register number or a typed k0 operand.
pub fn fixed_mask(number: u8, typed: bool) -> Result<(), &'static str> {
    if number >= 8 {
        return Err("source assembly fixed mask register is outside its bank");
    }
    if typed && number == 0 {
        return Err("assembly register k0 can only be clobbered");
    }
    Ok(())
}

/// The current lexical position in a template under the original profile.
#[derive(Clone, Copy, Default)]
enum Lexeme {
    #[default]
    Code,
    /// Code ending in `/`.
    Slash,
    Quoted,
    /// A quoted backslash, which takes the next byte.
    Escaped,
    /// A `#` comment, which a newline ends.
    Commented,
}
impl Lexeme {
    const fn next(self, byte: u8) -> Result<Self, &'static str> {
        Ok(match (self, byte) {
            (Self::Slash, b'/' | b'*') => return Err(COMMENT),
            (Self::Code | Self::Slash, b'"') => Self::Quoted,
            (Self::Code | Self::Slash, b'#') => Self::Commented,
            (Self::Code, b'/') => Self::Slash,
            (Self::Quoted, b'\\') => Self::Escaped,
            (Self::Quoted, b'"') | (Self::Commented, b'\n') | (Self::Code | Self::Slash, _) => {
                Self::Code
            }
            (Self::Quoted | Self::Escaped, _) => Self::Quoted,
            (Self::Commented, _) => Self::Commented,
        })
    }
    /// A placeholder becomes a register name: ordinary text in any state.
    const fn placeholder(self) -> Self {
        match self {
            Self::Code | Self::Slash => Self::Code,
            Self::Quoted | Self::Escaped => Self::Quoted,
            Self::Commented => Self::Commented,
        }
    }
}
/// The original profile joins the instruction's templates with newlines.
/// A double-quoted string with backslash escapes can contain comment markers.
/// Outside a string, a newline ends a `#` comment. The profile refuses
/// `/*` and `//` outside those contexts. The scan is linear in the template bytes.
#[derive(Default)]
pub struct Comments {
    lexeme: Lexeme,
    joined: bool,
}
impl Comments {
    /// Feed the next template's text around its sorted placeholder spans.
    ///
    /// # Errors
    /// Returns [`COMMENT`] at the first comment form other than `#`, or a
    /// range text when a span leaves its template.
    pub fn template(
        &mut self,
        text: &str,
        pieces: impl IntoIterator<Item = (u32, u32)>,
    ) -> Result<(), &'static str> {
        const OUTSIDE: &str = "assembly placeholder lies outside its template";
        if self.joined {
            self.lexeme = self.lexeme.next(b'\n')?;
        }
        self.joined = true;
        let bytes = text.as_bytes();
        let mut cursor = 0;
        for (start, end) in pieces {
            self.literal(bytes.get(cursor..start as usize).ok_or(OUTSIDE)?)?;
            self.lexeme = self.lexeme.placeholder();
            cursor = end as usize;
        }
        self.literal(bytes.get(cursor..).ok_or(OUTSIDE)?)
    }
    fn literal(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        for &byte in bytes {
            self.lexeme = self.lexeme.next(byte)?;
        }
        Ok(())
    }
}
