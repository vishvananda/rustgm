union Bits {
    integer: u32,
    bytes: [u8; 4],
}

union Word {
    pointer: *const u8,
    number: usize,
}

unsafe impl Sync for Word {}

static BITS: Bits = Bits {
    integer: 0x0403_0201,
};
static WORD: Word = Word { number: 7 };
static mut SPARE: Word = Word { number: 9 };

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(divisor: u8) -> u8 {
    1 / divisor
}

fn main() {
    check(unsafe { BITS.bytes[0] } == 1);
    check(unsafe { BITS.bytes[3] } == 4);
    check(unsafe { WORD.number } == 7);
    check(unsafe { SPARE.number } == 9);
}
