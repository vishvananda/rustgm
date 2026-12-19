// A borrow through a raw-pointer dereference is bounded by nothing the closure
// captures. When it fills the caller's open result type `U`, the caller may
// keep it beside its own earlier borrows and write through it.
struct Cell {
    value: u8,
}

fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn bump(pointer: *mut Cell) -> u8 {
    let y = 1u8;
    let z = &y;
    let value = apply(0u8, |_| unsafe { &mut (*pointer).value });
    *value += *z;
    *value
}

fn read(pointer: *const Cell) -> u8 {
    let y = 1u8;
    let z = &y;
    let value = apply(0u8, |_| unsafe { &(*pointer).value });
    *value + *z
}

fn main() {
    let mut cell = Cell { value: 4 };
    check(bump(&mut cell) == 5);
    check(read(&cell) == 6);
    check(cell.value == 5);
}
