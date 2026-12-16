//! Machine operand and instruction descriptions shared by syntax and `LowIR`.
#[path = "assembly/register.rs"]
mod register;
pub(crate) use register::ExplicitRegister;

#[path = "assembly/template.rs"]
pub(crate) mod template;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum AssemblyRegister {
    General,
    Byte,
    Abcd,
    Xmm,
    Ymm,
    Zmm,
    Mask,
    Eax,
    Ecx,
    Edx,
    Rax,
    Rdx,
    Rcx,
    Rdi,
    Rsi,
    Al,
    Explicit(ExplicitRegister),
}

impl AssemblyRegister {
    pub(crate) fn explicit(self) -> Option<ExplicitRegister> {
        use AssemblyRegister::{
            Abcd, Al, Byte, Eax, Ecx, Edx, Explicit, General, Mask, Rax, Rcx, Rdi, Rdx, Rsi, Xmm,
            Ymm, Zmm,
        };
        Some(match self {
            Eax | Ecx | Edx | Rax | Rdx | Rcx | Rdi | Rsi | Al => ExplicitRegister::legacy(self),
            Explicit(register) => register,
            General | Byte | Abcd | Xmm | Ymm | Zmm | Mask => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemoryInstruction {
    MoveBytes,
    MoveWords,
    StoreBytes,
    StoreWords,
    MoveBackward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MemoryAssembly(u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemoryOperand {
    Count,
    Destination,
    Source,
    Fill,
    LeadingCount,
    WordCount,
}

impl MemoryInstruction {
    pub(crate) fn operands(self) -> &'static [MemoryOperand] {
        use MemoryOperand::{Count, Destination, Fill, LeadingCount, Source, WordCount};
        match self {
            Self::MoveBytes | Self::MoveWords => &[Count, Destination, Source],
            Self::StoreBytes | Self::StoreWords => &[Count, Destination, Fill],
            Self::MoveBackward => &[Count, Destination, Source, LeadingCount, WordCount],
        }
    }

    pub(crate) fn output_mask(self) -> u8 {
        match self {
            Self::MoveBytes | Self::MoveWords => 3,
            Self::StoreBytes | Self::StoreWords => 1,
            Self::MoveBackward => 0,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::MoveBytes => "@rg.asm.rep.movsb",
            Self::MoveWords => "@rg.asm.rep.movsq",
            Self::StoreBytes => "@rg.asm.rep.stosb",
            Self::StoreWords => "@rg.asm.rep.stosq",
            Self::MoveBackward => "@rg.asm.rep.mov.backward",
        }
    }
}

impl MemoryAssembly {
    pub(crate) fn new(instruction: MemoryInstruction, retained: u8) -> Self {
        debug_assert_eq!(retained & !instruction.output_mask(), 0);
        Self((instruction as u8) << 2 | retained)
    }

    pub(crate) fn tag(self) -> u8 {
        self.0
    }

    pub(crate) fn from_tag(tag: u8) -> Option<Self> {
        let op = Self(tag);
        (tag >> 2 <= MemoryInstruction::MoveBackward as u8
            && op.retained() & !op.instruction().output_mask() == 0)
            .then_some(op)
    }

    pub(crate) fn instruction(self) -> MemoryInstruction {
        use MemoryInstruction::{MoveBackward, MoveBytes, MoveWords, StoreBytes, StoreWords};
        [MoveBytes, MoveWords, StoreBytes, StoreWords, MoveBackward][(self.0 >> 2) as usize]
    }

    pub(crate) fn retained(self) -> u8 {
        self.0 & 3
    }

    pub(crate) fn operands(self) -> &'static [MemoryOperand] {
        self.instruction().operands()
    }

    pub(crate) fn outputs(self) -> usize {
        self.retained().count_ones() as usize
    }
}

impl MemoryOperand {
    pub(crate) fn bits(self) -> &'static [u32] {
        match self {
            Self::Destination | Self::Source => &[],
            Self::Count | Self::LeadingCount => &[64, 32],
            Self::WordCount => &[64],
            Self::Fill => &[64, 8],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OperandKind {
    Int32,
    Int64,
    Float32,
    Float64,
    Vector16,
    Vector32,
    Vector64,
}

impl OperandKind {
    pub(crate) fn bytes(self) -> u32 {
        match self {
            Self::Int32 | Self::Float32 => 4,
            Self::Int64 | Self::Float64 => 8,
            Self::Vector16 => 16,
            Self::Vector32 => 32,
            Self::Vector64 => 64,
        }
    }

    pub(crate) fn register(self) -> AssemblyRegister {
        match self {
            Self::Int32 | Self::Int64 => AssemblyRegister::General,
            Self::Float32 | Self::Float64 | Self::Vector16 => AssemblyRegister::Xmm,
            Self::Vector32 => AssemblyRegister::Ymm,
            Self::Vector64 => AssemblyRegister::Zmm,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StreamingMove(u8);

#[derive(Clone, Copy)]
pub(crate) struct MoveDescription {
    pub(crate) mnemonic: &'static str,
    pub(crate) operand: OperandKind,
    pub(crate) feature: &'static str,
    pub(crate) load: bool,
    pub(crate) pure: bool,
}

// The first four entries preserve the streaming-store CFG tags. New entries
// are appended so separate artifacts can continue to decode the older tags.
const MOVES: [MoveDescription; 17] = {
    use OperandKind::{Float32, Float64, Int32, Int64, Vector16, Vector32, Vector64};
    [
        store("movntps", Vector16, "sse"),
        store("movntdq", Vector16, "sse2"),
        store("movnti", Int32, "sse2"),
        store("movnti", Int64, "sse2"),
        store("movntpd", Vector16, "sse2"),
        store("movntss", Float32, "sse4a"),
        store("movntsd", Float64, "sse4a"),
        store("vmovntps", Vector32, "avx"),
        store("vmovntpd", Vector32, "avx"),
        store("vmovntdq", Vector32, "avx"),
        store("vmovntps", Vector64, "avx512f"),
        store("vmovntpd", Vector64, "avx512f"),
        store("vmovntdq", Vector64, "avx512f"),
        load("movntdqa", Vector16, "sse4.1"),
        load("vmovntdqa", Vector32, "avx2"),
        load("vmovntdqa", Vector64, "avx512f"),
        MoveDescription {
            pure: false,
            ..load("movdqa", Vector16, "sse2")
        },
    ]
};

const fn store(
    mnemonic: &'static str,
    operand: OperandKind,
    feature: &'static str,
) -> MoveDescription {
    MoveDescription {
        mnemonic,
        operand,
        feature,
        load: false,
        pure: false,
    }
}

const fn load(
    mnemonic: &'static str,
    operand: OperandKind,
    feature: &'static str,
) -> MoveDescription {
    MoveDescription {
        mnemonic,
        operand,
        feature,
        load: true,
        pure: true,
    }
}

impl StreamingMove {
    pub(crate) fn describe(self) -> MoveDescription {
        MOVES[self.0 as usize]
    }

    pub(crate) fn tag(self) -> u8 {
        self.0
    }

    pub(crate) fn from_tag(tag: u8) -> Option<Self> {
        ((tag as usize) < MOVES.len()).then_some(Self(tag))
    }

    pub(crate) fn resolve(
        mnemonic: &str,
        modifier: Option<&str>,
        class: AssemblyRegister,
        load: bool,
    ) -> Option<Self> {
        MOVES
            .iter()
            .position(|op| {
                if op.mnemonic != mnemonic || op.load != load {
                    return false;
                }
                match op.operand {
                    OperandKind::Int32 => modifier == Some("e"),
                    OperandKind::Int64 => matches!(modifier, None | Some("r")),
                    OperandKind::Vector32 | OperandKind::Vector64 => {
                        modifier.is_none() && op.operand.register() == class
                    }
                    _ => modifier.is_none(),
                }
            })
            .and_then(|index| u8::try_from(index).ok())
            .map(Self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FloatAssembly(u8);

impl FloatAssembly {
    const OPERATIONS: [&'static str; 6] = [
        "sqrtss",
        "sqrtsd",
        "vfmadd213ss",
        "vfmadd213sd",
        "vfmaddss",
        "vfmaddsd",
    ];

    pub(crate) fn named(name: &str) -> Option<Self> {
        Self::OPERATIONS
            .iter()
            .position(|&operation| name == operation)
            .and_then(|index| u8::try_from(index).ok())
            .map(Self)
    }

    pub(crate) fn tag(self) -> u8 {
        self.0
    }

    pub(crate) fn from_tag(tag: u8) -> Option<Self> {
        (usize::from(tag) < Self::OPERATIONS.len()).then_some(Self(tag))
    }

    pub(crate) fn name(self) -> &'static str {
        Self::OPERATIONS[usize::from(self.0)]
    }

    pub(crate) fn inputs(self) -> usize {
        if self.0 < 2 { 1 } else { 3 }
    }

    pub(crate) fn fma4(self) -> bool {
        self.0 >= 4
    }

    pub(crate) fn float(self) -> crate::numeric::FloatType {
        use crate::numeric::FloatType;
        if self.0 & 1 == 0 {
            FloatType::F32
        } else {
            FloatType::F64
        }
    }
}

pub(crate) const ASM_NOSTACK: u16 = 1;
pub(crate) const ASM_PRESERVES_FLAGS: u16 = 2;
pub(crate) const ASM_PURE: u16 = 4;
pub(crate) const ASM_READONLY: u16 = 8;
pub(crate) const ASM_ATT: u16 = 16;
pub(crate) const ASM_NOMEM: u16 = 32;
pub(crate) const ASM_NORETURN: u16 = 64;
pub(crate) const ASM_RAW: u16 = 128;
pub(crate) const ASM_MAY_UNWIND: u16 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MaskedMove(u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskedMode {
    Merge,
    Zero,
    Store,
}

const MASKED_MOVES: [(&str, MaskedMode, &str); 9] = {
    use MaskedMode::{Merge, Store, Zero};
    [
        ("vmovss", Merge, "avx512f"),
        ("vmovss", Zero, "avx512f"),
        ("vmovss", Store, "avx512f"),
        ("vmovsd", Merge, "avx512f"),
        ("vmovsd", Zero, "avx512f"),
        ("vmovsd", Store, "avx512f"),
        ("vmovsh", Merge, "avx512fp16"),
        ("vmovsh", Zero, "avx512fp16"),
        ("vmovdqu16", Store, "avx512fp16"),
    ]
};

impl MaskedMove {
    pub(crate) fn tag(self) -> u8 {
        self.0
    }

    pub(crate) fn from_tag(tag: u8) -> Option<Self> {
        ((tag as usize) < MASKED_MOVES.len()).then_some(Self(tag))
    }

    pub(crate) fn resolve(mnemonic: &str, mode: MaskedMode) -> Option<Self> {
        MASKED_MOVES
            .iter()
            .position(|&(name, form, _)| (name, form) == (mnemonic, mode))
            .and_then(|index| u8::try_from(index).ok())
            .map(Self)
    }

    pub(crate) fn describe(self) -> (&'static str, MaskedMode, &'static str) {
        MASKED_MOVES[self.0 as usize]
    }

    pub(crate) fn inputs(self) -> usize {
        if self.describe().1 == MaskedMode::Zero {
            2
        } else {
            3
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum BitAction {
    Test,
    Set,
    Reset,
    Complement,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScalarAssembly {
    ReadFlags,
    WriteFlags,
    Bit(BitAction, bool),
    RegisterBarrier { pair: bool },
}

impl ScalarAssembly {
    pub(crate) fn tag(self) -> u8 {
        match self {
            Self::ReadFlags => 0,
            Self::WriteFlags => 1,
            Self::Bit(action, wide) => 2 + 2 * action as u8 + u8::from(wide),
            Self::RegisterBarrier { pair } => 16 + u8::from(pair),
        }
    }

    pub(crate) fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            0 => Some(Self::ReadFlags),
            1 => Some(Self::WriteFlags),
            2..=9 => {
                let action = [
                    BitAction::Test,
                    BitAction::Set,
                    BitAction::Reset,
                    BitAction::Complement,
                ];
                Some(Self::Bit(action[(tag as usize - 2) / 2], tag & 1 != 0))
            }
            16 | 17 => Some(Self::RegisterBarrier { pair: tag == 17 }),
            _ => None,
        }
    }

    pub(crate) fn arity(self) -> usize {
        match self {
            Self::ReadFlags => 0,
            Self::WriteFlags => 1,
            Self::Bit(..) => 2,
            Self::RegisterBarrier { pair } => 1 + usize::from(pair),
        }
    }

    pub(crate) fn mnemonic(self) -> &'static str {
        use BitAction::{Complement, Reset, Set, Test};
        match self {
            Self::ReadFlags => "pushfq",
            Self::WriteFlags => "popfq",
            Self::Bit(Test, false) => "btl",
            Self::Bit(Set, false) => "btsl",
            Self::Bit(Reset, false) => "btrl",
            Self::Bit(Complement, false) => "btcl",
            Self::Bit(Test, true) => "btq",
            Self::Bit(Set, true) => "btsq",
            Self::Bit(Reset, true) => "btrq",
            Self::Bit(Complement, true) => "btcq",
            Self::RegisterBarrier { .. } => "register-barrier",
        }
    }
}
