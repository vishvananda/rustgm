#![feature(const_unsigned_bigint_helpers, signed_bigint_helpers)]

use std::hint::black_box;

const UNSIGNED: (u128, u128) =
    u128::MAX.carrying_mul_add(u128::MAX, u128::MAX, u128::MAX);
const SIGNED: (u128, i128) = i128::MIN.carrying_mul_add(-1, -1, -2);

fn main() {
    let (low, high) = black_box((1u128 << 127) + 5).carrying_mul_add(
        black_box((1u128 << 64) + 3),
        black_box(u128::MAX),
        10,
    );
    let (signed_low, signed_high) =
        black_box(i128::MIN).carrying_mul_add(black_box(3), -9, 5);
    let (word_low, word_high) = black_box(u64::MAX).carrying_mul_add(7, 12, 2);
    println!("{} {}", UNSIGNED.0, UNSIGNED.1);
    println!("{} {}", SIGNED.0, SIGNED.1);
    println!("{low} {high}");
    println!("{signed_low} {signed_high}");
    println!("{word_low} {word_high}");
}
