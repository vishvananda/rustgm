#![feature(offset_of_enum)]

use std::mem::offset_of;

#[repr(C)]
struct Inner {
    byte: u8,
    word: u32,
}

#[repr(C)]
struct Outer<T> {
    prefix: u8,
    payload: T,
}

#[repr(C, packed)]
struct Packed {
    byte: u8,
    word: u32,
}

#[repr(C)]
union Union {
    byte: u8,
    word: u64,
}

#[repr(C, u8)]
enum Tagged {
    Data { payload: Inner },
    Empty,
}

type Tuple = ((u32, u32), (u32, u32));

const NESTED: usize = offset_of!(Outer<Inner>, payload.word);
const NESTED_GENERIC: usize = query::<Inner>();
const PACKED: usize = offset_of!(Packed, word);
const UNION: usize = offset_of!(Union, word);
const TUPLE: usize = offset_of!(Tuple, 1.1);
const ENUM: usize = offset_of!(Tagged, Data.payload.word);
const ENUM_PREFIX: usize = offset_of!(Tagged, Data.payload);

const fn query<T>() -> usize {
    offset_of!(Outer<T>, payload)
}

fn main() {
    println!("{NESTED} {NESTED_GENERIC} {PACKED} {UNION} {TUPLE} {ENUM} {ENUM_PREFIX}");
}
