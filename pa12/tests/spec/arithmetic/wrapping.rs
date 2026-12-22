// Without overflow checks (`--overflow-checks=no`), integer `+`, `-`
// and `*` wrap, a negation of the least value is itself, and a shift's
// amount is taken modulo the width: no check and no panic path in the
// LowIR. Division still checks its divisor.

#[inline(never)]
fn byte(x: u8) -> u8 {
    x
}

#[inline(never)]
fn word(x: i32) -> i32 {
    x
}

#[inline(never)]
fn long(x: i64) -> i64 {
    x
}

#[inline(never)]
fn amount(x: u32) -> u32 {
    x
}

// Aborts unless `ok`: an index out of the array's bounds.
fn check(ok: bool) -> u8 {
    let slots = [7u8; 1];
    slots[if ok { 0 } else { 1 }]
}

fn main() {
    check(byte(250) + 10 == 4);
    check(byte(3) - 5 == 254);
    check(byte(200) * 2 == 144);
    check(word(2147483647) + 1 == -2147483647 - 1);
    check(-long(-9223372036854775807 - 1) == -9223372036854775807 - 1);
    check(amount(1) << amount(40) == 256);
    check(word(-256) >> amount(36) == -16);
    check(word(7) / word(2) == 3);
}
