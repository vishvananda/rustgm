// The automatic borrow of `cell` is the source of the closure's result.
// `cell` is local to the closure body, so the result cannot outlive it.
struct Cell {
    value: u8,
}

impl Cell {
    fn get(&self) -> &u8 {
        &self.value
    }
}

fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn main() {
    let value = apply(1u8, |v| {
        let cell = Cell { value: v };
        cell.get()
    });
    let _ = *value;
}
