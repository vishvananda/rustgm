// The leading- and trailing-zero counts are the machine's bit scans
// (`unary clz`, `unary ctz`), which leave a zero operand's count
// unspecified: a narrow operand is scanned widened with a marker bit
// past its own, a 64-bit one with its low bit set when it is zero. Each
// named function below is one intrinsic at one width, checked against
// a count by shifts over every single bit, zero, all ones and random
// values. Prints one checksum line.
#![feature(core_intrinsics)]
#![allow(internal_features)]
use std::intrinsics::{ctlz, ctlz_nonzero, cttz, cttz_nonzero};

macro_rules! scans {
    ($($leading:ident $trailing:ident $ty:ty;)*) => {$(
        #[unsafe(no_mangle)]
        pub fn $leading(x: $ty) -> u32 {
            ctlz(x)
        }

        #[unsafe(no_mangle)]
        pub fn $trailing(x: $ty) -> u32 {
            cttz(x)
        }
    )*};
}

scans! {
    leading8 trailing8 u8;
    leading16 trailing16 i16;
    leading32 trailing32 u32;
    leading64 trailing64 u64;
    leading128 trailing128 u128;
}

#[unsafe(no_mangle)]
pub fn leading_nonzero(x: u64) -> u32 {
    unsafe { ctlz_nonzero(x) }
}

#[unsafe(no_mangle)]
pub fn trailing_nonzero(x: u16) -> u32 {
    unsafe { cttz_nonzero(x) }
}

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// The zero bits above and below the set bits of `x`'s low `width`.
fn counts(x: u128, width: u32) -> (u32, u32) {
    let (mut leading, mut trailing) = (0, 0);
    while leading < width && x >> (width - 1 - leading) & 1 == 0 {
        leading += 1;
    }
    while trailing < width && x >> trailing & 1 == 0 {
        trailing += 1;
    }
    (leading, trailing)
}

struct Tally {
    sum: u64,
    wrong: u32,
}

impl Tally {
    fn check(&mut self, what: &str, x: u128, got: (u32, u32), want: (u32, u32)) {
        self.sum = self.sum.rotate_left(7) ^ (got.0 as u64) << 8 ^ got.1 as u64;
        if got != want {
            if self.wrong < 8 {
                println!("{what} of {x:#x}: {got:?} is not {want:?}");
            }
            self.wrong += 1;
        }
    }
}

fn main() {
    let mut tally = Tally { sum: 0, wrong: 0 };
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut values: Vec<u128> = vec![0, u128::MAX];
    for bit in 0..128 {
        values.push(1 << bit);
        values.push(u128::MAX << bit);
        values.push(u128::MAX >> bit);
    }
    for _ in 0..2000 {
        let wide = (next(&mut state) as u128) << 64 | next(&mut state) as u128;
        values.push(wide >> (next(&mut state) % 128));
        values.push(wide << (next(&mut state) % 128));
    }
    for &x in &values {
        tally.check("u8", x, (leading8(x as u8), trailing8(x as u8)), counts(x & 0xff, 8));
        tally.check("i16", x, (leading16(x as i16), trailing16(x as i16)), counts(x & 0xffff, 16));
        let low = x & 0xffff_ffff;
        tally.check("u32", x, (leading32(x as u32), trailing32(x as u32)), counts(low, 32));
        let low = x & 0xffff_ffff_ffff_ffff;
        tally.check("u64", x, (leading64(x as u64), trailing64(x as u64)), counts(low, 64));
        tally.check("u128", x, (leading128(x), trailing128(x)), counts(x, 128));
        if x as u64 != 0 {
            tally.check("nonzero u64", x, (leading_nonzero(x as u64), 0), (counts(low, 64).0, 0));
        }
        if x as u16 != 0 {
            let want = counts(x & 0xffff, 16).1;
            tally.check("nonzero u16", x, (0, trailing_nonzero(x as u16)), (0, want));
        }
    }
    println!("bit scans: checksum {:016x}, {} wrong", tally.sum, tally.wrong);
    if tally.wrong != 0 {
        std::process::exit(1);
    }
}
