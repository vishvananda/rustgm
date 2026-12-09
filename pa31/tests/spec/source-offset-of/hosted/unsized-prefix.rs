use std::fmt::Debug;
use std::mem::offset_of;

#[repr(C)]
struct Record<T: ?Sized> {
    tag: u8,
    word: u32,
    tail: T,
}

#[repr(C)]
struct Container<T: ?Sized> {
    marker: u8,
    fixed: Record<[u64; 1]>,
    tail: T,
}

const ERASED: usize = offset_of!(Record<dyn Debug>, word);
const LENGTH: usize = offset_of!(Record<[u64]>, word);
const NESTED: usize = offset_of!(Container<dyn Debug>, fixed.word);
const FIRST: usize = offset_of!(Container<dyn Debug>, marker);

fn main() {
    println!("{ERASED} {LENGTH} {NESTED} {FIRST}");
}
