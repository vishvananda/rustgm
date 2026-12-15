#![no_std]
#![feature(pattern_types, pattern_type_macro)]

use core::pattern_type;

type Small = pattern_type!(usize is 0..=15);

fn movable<T: Unpin>() {}

pub fn check() {
    movable::<Small>();
}
