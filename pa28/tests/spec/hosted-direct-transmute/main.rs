use std::cell::Cell;
use std::hint::black_box;
use std::mem::transmute;

#[repr(transparent)]
pub struct Bytes([u8; 4]);

#[unsafe(no_mangle)]
#[inline(never)]
pub fn as_bytes(value: u32) -> Bytes {
    // Every bit pattern is valid for a four-byte array.
    unsafe { transmute(value) }
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn from_bytes(value: Bytes) -> u32 {
    // The input only has byte alignment. The result owns all four bytes.
    unsafe { transmute(value) }
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn signed_view(value: &u32) -> &i32 {
    // Both types accept all the same bits and have the same alignment.
    unsafe { transmute(value) }
}

#[repr(transparent)]
pub struct Source<'a>(&'a Cell<u32>);

#[repr(transparent)]
pub struct Target<'a>(&'a Cell<u32>);

impl Drop for Source<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 100);
    }
}

impl Drop for Target<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn transfer(value: Source<'_>) -> Target<'_> {
    // Both wrappers own the same kind of shared reference for the same lifetime.
    unsafe { transmute(value) }
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn empty(counter: &Cell<u32>) -> [u8; 0] {
    // Both types have size zero. Evaluating the input still matters.
    unsafe { transmute(counter.set(counter.get() + 1)) }
}

fn main() {
    for value in [0, 1, 0x8040_2010, u32::MAX] {
        let mut bytes = as_bytes(black_box(value));
        assert_eq!(bytes.0, value.to_le_bytes());
        bytes.0[1] ^= 0xff;
        assert_eq!(from_bytes(black_box(bytes)), value ^ 0xff00);
        let signed = signed_view(black_box(&value));
        assert_eq!(*signed, value as i32);
        assert_eq!(signed as *const i32 as usize, &value as *const u32 as usize);
    }
    let counter = Cell::new(0);
    let target = transfer(black_box(Source(&counter)));
    assert_eq!(counter.get(), 0);
    drop(target);
    assert_eq!(counter.get(), 1);
    assert_eq!(empty(&counter).len(), 0);
    assert_eq!(counter.get(), 2);
    println!("direct transmute ok");
}
