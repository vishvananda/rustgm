use super::AssemblyRegister;

// The slot identifies overlapping register views. The width distinguishes
// encodings within that slot, including the high GPR byte.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) struct ExplicitRegister {
    slot: u8,
    view: View,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
#[repr(u8)]
enum View {
    Byte,
    HighByte,
    Word,
    Dword,
    Qword,
    Xmm,
    Ymm,
    Zmm,
    Mask,
    X87,
    Mmx,
    Tile,
}

const MASK_START: u8 = 48;
const X87_START: u8 = 56;
const MMX_START: u8 = 64;
const TILE_START: u8 = 72;

impl ExplicitRegister {
    pub(crate) fn call_clobbers(sysv: bool) -> impl Iterator<Item = Self> {
        use View::{Mask, Mmx, Qword, Tile, X87, Xmm};
        [0, 1, 2, 6, 7, 8, 9, 10, 11]
            .into_iter()
            .filter(move |slot| sysv || !matches!(slot, 6 | 7))
            .map(|slot| Self { slot, view: Qword })
            // Win64 preserves only the low 128 bits of registers 6 through 15.
            // LowIR names the physical register here and cannot clobber only its upper lanes.
            .chain((16..MASK_START).map(|slot| Self { slot, view: Xmm }))
            .chain(
                [
                    (MASK_START, Mask),
                    (X87_START, X87),
                    (MMX_START, Mmx),
                    (TILE_START, Tile),
                ]
                .into_iter()
                .flat_map(|(first, view)| (first..first + 8).map(move |slot| Self { slot, view })),
            )
    }

    pub(super) fn legacy(register: AssemblyRegister) -> Self {
        use AssemblyRegister::{Al, Eax, Ecx, Edx, Rax, Rcx, Rdi, Rdx, Rsi};
        let (slot, view) = match register {
            Al => (0, View::Byte),
            Eax => (0, View::Dword),
            Rax => (0, View::Qword),
            Ecx => (1, View::Dword),
            Rcx => (1, View::Qword),
            Edx => (2, View::Dword),
            Rdx => (2, View::Qword),
            Rsi => (6, View::Qword),
            Rdi => (7, View::Qword),
            _ => unreachable!(),
        };
        Self { slot, view }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        use View::{Byte, Dword, HighByte, Mask, Mmx, Qword, Tile, Word, X87, Xmm, Ymm, Zmm};
        const GENERAL: &[[&str; 5]] = &[
            ["al", "ah", "ax", "eax", "rax"],
            ["cl", "ch", "cx", "ecx", "rcx"],
            ["dl", "dh", "dx", "edx", "rdx"],
            ["bl", "bh", "bx", "ebx", "rbx"],
            ["spl", "", "sp", "esp", "rsp"],
            ["bpl", "", "bp", "ebp", "rbp"],
            ["sil", "", "si", "esi", "rsi"],
            ["dil", "", "di", "edi", "rdi"],
        ];
        if name.is_empty() {
            return None;
        }
        for (slot, names) in GENERAL.iter().enumerate() {
            if let Some(index) = names.iter().position(|&spelling| spelling == name) {
                return Some(Self {
                    slot: u8::try_from(slot).ok()?,
                    view: [Byte, HighByte, Word, Dword, Qword][index],
                });
            }
        }
        if let Some(tail) = name.strip_prefix('r') {
            let (digits, view) = match tail.as_bytes().last() {
                Some(b'b') => (&tail[..tail.len() - 1], Byte),
                Some(b'w') => (&tail[..tail.len() - 1], Word),
                Some(b'd') => (&tail[..tail.len() - 1], Dword),
                _ => (tail, Qword),
            };
            if let Some(slot) = decimal(digits).filter(|slot| (8..16).contains(slot)) {
                return Some(Self { slot, view });
            }
        }
        if name == "st" {
            return Some(Self {
                slot: X87_START,
                view: X87,
            });
        }
        for (prefix, suffix, start, count, view) in [
            ("xmm", "", 16, 32, Xmm),
            ("ymm", "", 16, 32, Ymm),
            ("zmm", "", 16, 32, Zmm),
            ("k", "", MASK_START, 8, Mask),
            ("st(", ")", X87_START, 8, X87),
            ("mm", "", MMX_START, 8, Mmx),
            ("tmm", "", TILE_START, 8, Tile),
        ] {
            if let Some(index) = name
                .strip_prefix(prefix)
                .and_then(|tail| tail.strip_suffix(suffix))
                .and_then(decimal)
                .filter(|&index| index < count)
            {
                return Some(Self {
                    slot: start + index,
                    view,
                });
            }
        }
        None
    }

    pub(crate) fn class(self) -> AssemblyRegister {
        match self.view {
            View::Byte | View::HighByte => AssemblyRegister::Byte,
            View::Word | View::Dword | View::Qword => AssemblyRegister::General,
            View::Xmm => AssemblyRegister::Xmm,
            View::Ymm => AssemblyRegister::Ymm,
            View::Zmm => AssemblyRegister::Zmm,
            View::Mask => AssemblyRegister::Mask,
            View::Mmx | View::X87 | View::Tile => AssemblyRegister::Explicit(self),
        }
    }

    pub(crate) fn wire(self) -> (u8, u8) {
        (self.slot, self.view as u8)
    }

    pub(crate) fn from_wire(slot: u8, view: u8) -> Option<Self> {
        use View::{Byte, Dword, HighByte, Mask, Mmx, Qword, Tile, Word, X87, Xmm, Ymm, Zmm};
        let (view, valid) = match view {
            0 => (Byte, slot < 16),
            1 => (HighByte, slot < 4),
            2 => (Word, slot < 16),
            3 => (Dword, slot < 16),
            4 => (Qword, slot < 16),
            5 => (Xmm, (16..MASK_START).contains(&slot)),
            6 => (Ymm, (16..MASK_START).contains(&slot)),
            7 => (Zmm, (16..MASK_START).contains(&slot)),
            8 => (Mask, (MASK_START..X87_START).contains(&slot)),
            9 => (X87, (X87_START..MMX_START).contains(&slot)),
            10 => (Mmx, (MMX_START..TILE_START).contains(&slot)),
            11 => (Tile, (TILE_START..TILE_START + 8).contains(&slot)),
            _ => return None,
        };
        valid.then_some(Self { slot, view })
    }

    pub(crate) fn required_feature(self) -> Option<&'static str> {
        match self.view {
            View::Xmm | View::Ymm if self.slot >= 32 => Some("avx512f"),
            View::Ymm => Some("avx"),
            View::Zmm | View::Mask => Some("avx512f"),
            View::Tile => Some("amx-tile"),
            _ => None,
        }
    }

    pub(crate) fn number(self) -> u8 {
        match self.view {
            View::Xmm | View::Ymm | View::Zmm => self.slot - 16,
            View::Mask => self.slot - MASK_START,
            View::X87 => self.slot - X87_START,
            View::Mmx => self.slot - MMX_START,
            View::Tile => self.slot - TILE_START,
            _ => self.slot,
        }
    }

    pub(crate) fn is_high_byte(self) -> bool {
        self.view == View::HighByte
    }

    pub(crate) fn clobber_bank(self) -> Option<&'static str> {
        match self.view {
            View::X87 => Some("st"),
            View::Mmx => Some("mm"),
            View::Tile => Some("tmm"),
            _ => None,
        }
    }

    pub(crate) fn overlap_bit(self) -> u128 {
        1 << self.slot
    }

    pub(crate) fn reserved(self) -> bool {
        matches!(self.slot, 3..=5)
    }

    pub(crate) fn clobber_only(self) -> Option<&'static str> {
        match self.view {
            View::Mask if self.slot == MASK_START => {
                Some("assembly register k0 can only be clobbered")
            }
            View::X87 | View::Mmx | View::Tile => Some("assembly register can only be clobbered"),
            _ => None,
        }
    }
}

fn decimal(digits: &str) -> Option<u8> {
    (digits.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && (digits.len() == 1 || !digits.starts_with('0')))
    .then(|| digits.parse().ok())
    .flatten()
}
