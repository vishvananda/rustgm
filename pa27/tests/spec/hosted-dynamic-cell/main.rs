use std::cell::UnsafeCell;

trait Erased {}
impl Erased for u32 {}

#[repr(C)]
struct Record<T: ?Sized> {
    tag: u16,
    tail: T,
}
impl Erased for Record<u32> {}

const fn erased_scalar(slot: &UnsafeCell<dyn Erased>) -> u32 {
    let pointer = slot.get().cast::<u32>();
    unsafe {
        *pointer += 5;
        *pointer
    }
}

const fn erased_product(slot: &UnsafeCell<dyn Erased>) -> (u16, u32) {
    let pointer = slot.get().cast::<Record<u32>>();
    unsafe {
        (*pointer).tag += 3;
        (*pointer).tail += 31;
        ((*pointer).tag, (*pointer).tail)
    }
}

const fn exercise(start: u32) -> (u32, u16, u32) {
    let scalar = UnsafeCell::new(start);
    let product = UnsafeCell::new(Record {
        tag: 7,
        tail: 2 * start,
    });
    let scalar = erased_scalar(&scalar);
    let (tag, tail) = erased_product(&product);
    (scalar, tag, tail)
}

const STATIC: (u32, u16, u32) = exercise(12);

fn main() {
    let runtime = exercise(21);
    println!("{} {} {}", STATIC.0, STATIC.1, STATIC.2);
    println!("{} {} {}", runtime.0, runtime.1, runtime.2);
}
