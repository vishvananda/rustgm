use std::cell::Cell;
use std::mem::{ManuallyDrop, size_of, size_of_val};

#[repr(align(64))]
struct Mark<'a>(&'a Cell<usize>, usize);
impl Drop for Mark<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() * 10 + self.1);
    }
}
trait Erased {}
impl Erased for Mark<'_> {}

#[repr(C)]
struct Record<'a, T: ?Sized> {
    bytes: &'a Cell<usize>,
    field: T,
}
impl<T: ?Sized> Drop for Record<'_, T> {
    fn drop(&mut self) {
        self.bytes.set(size_of_val(&self.field));
    }
}
fn main() {
    let bytes = Cell::new(0);
    let trace = Cell::new(0);
    let mut owner = ManuallyDrop::new(Record {
        bytes: &bytes,
        field: [Mark(&trace, 1), Mark(&trace, 2)],
    });
    let wide: &mut Record<'_, [Mark<'_>]> = &mut *owner;
    // SAFETY: the local owns this storage and ManuallyDrop prevents a second drop.
    unsafe { std::ptr::drop_in_place(wide) };
    assert_eq!(bytes.get(), 2 * size_of::<Mark<'_>>());
    assert_eq!(trace.get(), 12);
    let mut trivial = ManuallyDrop::new(Record {
        bytes: &bytes,
        field: [1u16, 2, 3],
    });
    let slice: &mut Record<'_, [u16]> = &mut *trivial;
    // SAFETY: this is the only drop of the uniquely borrowed record.
    unsafe { std::ptr::drop_in_place(slice) };
    assert_eq!(bytes.get(), 6);
    let mut other = ManuallyDrop::new(Record {
        bytes: &bytes,
        field: Mark(&trace, 3),
    });
    let erased: &mut Record<'_, dyn Erased + '_> = &mut *other;
    // SAFETY: this is the only drop of the uniquely borrowed record.
    unsafe { std::ptr::drop_in_place(erased) };
    assert_eq!(bytes.get(), size_of::<Mark<'_>>());
    assert_eq!(trace.get(), 123);
    println!("{} {}", bytes.get(), trace.get());
}
