// Reading through the raw pointer does not make the closure's own local
// unbounded: the automatic borrow of `copy` cannot outlive the closure body.
struct Cell {
    value: u8,
}

impl Cell {
    fn slot(&mut self) -> &mut u8 {
        &mut self.value
    }
}

fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn slot<'a>(pointer: *mut Cell) -> &'a mut u8 {
    let value = apply(pointer, |p| unsafe {
        let mut copy = Cell { value: (*p).value };
        copy.slot()
    });
    value
}

fn main() {
    let mut cell = Cell { value: 1 };
    *slot(&mut cell) += 1;
}
