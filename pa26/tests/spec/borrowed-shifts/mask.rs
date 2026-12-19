use core::ops::{Shl, Shr};

fn main() {
    let bits = 42u32;
    let index = &3usize;
    let mask = bits & (1 << index);
    let shifted = (64 >> index) + bits;
    if mask != 8 || shifted != 50 || bits.shl(index).shr(index) != bits {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
