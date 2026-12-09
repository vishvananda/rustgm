use std::cell::UnsafeCell;

trait Erased {
    fn number(&self) -> u64;
}
impl Erased for u64 {
    fn number(&self) -> u64 { *self }
}

#[repr(C)]
struct Inner<T: ?Sized> {
    value: u16,
    tail: T,
}
#[repr(C)]
struct Outer<T: ?Sized> {
    tag: u8,
    nested: T,
}

const fn change(cell: &UnsafeCell<Outer<Inner<dyn Erased>>>) -> (u8, u16) {
    let pointer = cell.get();
    unsafe {
        (*pointer).tag += 3;
        (*pointer).nested.value += 5;
        ((*pointer).tag, (*pointer).nested.value)
    }
}

const fn exercise(tag: u8, value: u16) -> (u8, u16) {
    let cell = UnsafeCell::new(Outer { tag, nested: Inner { value, tail: 29u64 } });
    change(&cell)
}

const MEMO: (u8, u16) = exercise(7, 101);

fn main() {
    let runtime = exercise(11, 203);
    let v: &dyn Erased = &29u64;
    println!("{} {} {} {} {}", MEMO.0, MEMO.1, runtime.0, runtime.1, v.number());
}
