#![allow(internal_features)]
#![feature(const_trait_impl, core_intrinsics, disjoint_bitor, uint_carryless_mul)]

use core::intrinsics::{carryless_mul, disjoint_bitor};
use std::hint::black_box;

macro_rules! product {
    ($ty:ty) => {{
        const HIGH: $ty = 1 << (<$ty>::BITS - 1);
        const PRODUCT: $ty = carryless_mul(HIGH | 0b1011, 0b1101);
        assert_eq!(PRODUCT, HIGH | 0b1111111);
        let left = black_box(HIGH | 0b1011);
        let right = black_box(0b1101);
        assert_eq!(carryless_mul(left, right), PRODUCT);
        assert_eq!(carryless_mul(left, black_box(0)), 0);
        assert_eq!(carryless_mul(left, black_box(2)), 0b10110);
    }};
}

macro_rules! disjoint {
    ($ty:ty) => {{
        const HIGH: $ty = (1 as $ty) << (<$ty>::BITS - 1);
        const RESULT: $ty = unsafe { disjoint_bitor(HIGH, 5 as $ty) };
        assert_eq!(RESULT, HIGH | 5 as $ty);
        let (left, right) = (black_box(HIGH), black_box(5 as $ty));
        assert_eq!(unsafe { disjoint_bitor(left, right) }, RESULT);
    }};
}

fn main() {
    product!(u8);
    product!(u16);
    product!(u32);
    product!(u64);
    product!(u128);
    product!(usize);
    disjoint!(u8);
    disjoint!(u16);
    disjoint!(u32);
    disjoint!(u64);
    disjoint!(u128);
    disjoint!(usize);
    disjoint!(i8);
    disjoint!(i16);
    disjoint!(i32);
    disjoint!(i64);
    disjoint!(i128);
    disjoint!(isize);
    const FLAG: bool = unsafe { disjoint_bitor(false, true) };
    assert!(FLAG);
    assert!(unsafe { disjoint_bitor(black_box(true), black_box(false)) });
    println!("bit arithmetic matched at every selected width in constants and at runtime");
}
