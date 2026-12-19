// The `move` closure copies the raw pointer into its environment. The
// automatic receiver borrow through it is unbounded, so the result can
// outlive the closure.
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
    let value = apply(0u8, move |_| unsafe { (*pointer).slot() });
    value
}

fn main() {
    let mut cell = Cell { value: 1 };
    *slot(&mut cell) += 1;
    check(cell.value == 2);
}
