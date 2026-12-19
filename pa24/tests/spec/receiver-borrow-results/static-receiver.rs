// A method call borrows its receiver automatically. That borrow is a source
// of the closure's result just like an explicit `&CELL.value`. Here it
// borrows a static, so the result outlives the closure.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Cell {
    value: u8,
}

impl Cell {
    fn get(&self) -> &u8 {
        &self.value
    }
}

static CELL: Cell = Cell { value: 7 };

fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn lookup() -> &'static u8 {
    let value = apply(0u8, |_| CELL.get());
    value
}

fn main() {
    check(*lookup() == 7);
}
