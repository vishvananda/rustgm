//! A library whose bodies panic only through checked operations: no generic
//! items, no macro calls and no calls into the standard library.

pub fn double(value: u32) -> u32 {
    value * 2
}

pub fn pick(values: &[u8], index: usize) -> u8 {
    values[index]
}

pub fn share(total: i32, parts: i32) -> i32 {
    total / parts
}
