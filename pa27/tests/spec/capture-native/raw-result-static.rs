// The caller chooses the result's lifetime after the closure is formed: a
// borrow through a raw pointer that fills `U` can be bound to a local first
// and then returned as `'static`, also from a closure consumed as `FnOnce`.
struct Cell {
    value: u8,
}

fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn once<U, F: FnOnce() -> U>(f: F) -> U {
    f()
}

fn leak(pointer: *mut Cell) -> &'static mut u8 {
    let value = apply(0u8, |_| unsafe { &mut (*pointer).value });
    value
}

fn leak_once(pointer: *mut Cell) -> &'static mut u8 {
    let value = once(|| unsafe { &mut (*pointer).value });
    value
}

fn main() {
    let mut cell = Cell { value: 4 };
    *leak(&mut cell) += 1;
    check(cell.value == 5);
    *leak_once(&mut cell) += 1;
    check(cell.value == 6);
}
