use std::arch::asm;

// An explicit general register has one identity under each of its names:
// "ax", "eax" and "rax" all name RAX, and the operand type, not the
// spelling, selects the width. Each division below reads RDX:RAX and
// writes the quotient to RAX and the remainder to RDX.

macro_rules! divide {
    () => {
        "div {0:r}"
    };
}

// The template comes from a macro and the dividend halves use the
// 16-bit names, as in num-bigint's x86-64 `div_wide`.
fn word_names(high: u64, low: u64, divisor: u64) -> (u64, u64) {
    let (quotient, remainder);
    unsafe {
        asm!(
            divide!(),
            in(reg) divisor,
            inout("dx") high => remainder,
            inout("ax") low => quotient,
            options(pure, nomem, nostack),
        );
    }
    (quotient, remainder)
}

fn dword_names(high: u64, low: u64, divisor: u64) -> (u64, u64) {
    let (quotient, remainder);
    unsafe {
        asm!(
            "div {}",
            in(reg) divisor,
            inlateout("eax") low => quotient,
            inlateout("edx") high => remainder,
            options(pure, nomem, nostack),
        );
    }
    (quotient, remainder)
}

fn qword_names(high: u64, low: u64, divisor: u64) -> (u64, u64) {
    let (quotient, remainder);
    unsafe {
        asm!(
            "div {0}",
            in(reg) divisor,
            inout("rdx") high => remainder,
            inlateout("ax") low => quotient,
            options(pure, nomem, nostack),
        );
    }
    (quotient, remainder)
}

// Two names of one register cannot carry separate operands.
#[cfg(reject_overlap)]
fn overlapping_names(high: u64, low: u64, divisor: u64) -> (u64, u64) {
    let (quotient, remainder);
    unsafe {
        asm!(
            "div {0:r}",
            in(reg) divisor,
            inout("dx") high => remainder,
            inout("rdx") low => quotient,
            options(pure, nomem, nostack),
        );
    }
    (quotient, remainder)
}

fn expected(high: u64, low: u64, divisor: u64) -> (u64, u64) {
    let dividend = (u128::from(high) << 64) | u128::from(low);
    let divisor = u128::from(divisor);
    ((dividend / divisor) as u64, (dividend % divisor) as u64)
}

fn main() {
    let cases = [
        (0, 1_000_000_007, 10),
        (5, 0x1234_5678_9abc_def0, 7),
        (0x7fff_ffff, 0xffff_ffff_ffff_ffff, 0x8000_0000_0000_0001),
        (0xffff_fffe, 0x0123_4567_89ab_cdef, 0xffff_ffff),
    ];
    #[cfg(reject_overlap)]
    let _ = overlapping_names(0, 1, 2);
    for (high, low, divisor) in cases {
        let want = expected(high, low, divisor);
        assert_eq!(word_names(high, low, divisor), want);
        assert_eq!(dword_names(high, low, divisor), want);
        assert_eq!(qword_names(high, low, divisor), want);
        println!("{high:#x}:{low:#x} / {divisor:#x} = {:#x} rem {:#x}", want.0, want.1);
    }
}
