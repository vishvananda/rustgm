#![cfg_attr(not(ungated), feature(offset_of_slice))]

#[repr(C)]
struct Header<T: ?Sized> {
    tag: u8,
    payload: T,
}

const BYTE_TAIL: usize = std::mem::offset_of!(Header<[u8]>, payload);
const WORD_TAIL: usize = std::mem::offset_of!(Header<[u64]>, payload);

#[cfg(dynamic)]
const DYNAMIC: usize = std::mem::offset_of!(Header<dyn std::fmt::Debug>, payload);

fn selected() -> usize {
    std::mem::offset_of!(Header<[u32]>, payload)
}

fn main() {
    println!("{BYTE_TAIL} {WORD_TAIL} {}", selected());
}
