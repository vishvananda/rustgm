use std::cell::Cell;
use std::mem::size_of_val;

struct Record<'a, T: ?Sized> {
    bytes: &'a Cell<usize>,
    tail: T,
}

impl<T: ?Sized> Drop for Record<'_, T> {
    fn drop(&mut self) {
        self.bytes.set(size_of_val(&self.tail));
    }
}

trait Erased {}
impl Erased for u64 {}

fn main() {
    let bytes = Cell::new(0);
    let slice: Box<Record<'_, [u16]>> = Box::new(Record {
        bytes: &bytes,
        tail: [1u16, 2, 3],
    });
    drop(slice);
    let first = bytes.get();
    let object: Box<Record<'_, dyn Erased>> = Box::new(Record {
        bytes: &bytes,
        tail: 9u64,
    });
    drop(object);
    println!("{} {}", first, bytes.get());
}
