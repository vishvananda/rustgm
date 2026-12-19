// The mutable form of local-receiver.rs: the automatic `&mut cell` borrow
// cannot outlive the closure body that owns `cell`.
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

fn main() {
    let value = apply(1u8, |v| {
        let mut cell = Cell { value: v };
        cell.slot()
    });
    *value += 1;
}
