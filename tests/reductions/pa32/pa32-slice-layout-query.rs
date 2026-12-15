#![no_std]
struct Cell<T>(T);
pub struct Storage<'a, T>(&'a [Cell<T>]);
pub fn size(a: &Storage<u16>) -> usize {
    core::mem::size_of_val(a.0)
}
