// The closure's result fills the caller's open type `U`. The closure numbers
// its lifetimes in its own frame, so the caller receives the exported result,
// here a borrow of a static, and not whichever caller lifetime shares the
// closure-local number, such as the earlier borrow of `y`.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Cell {
    value: u8,
}

static CELL: Cell = Cell { value: 7 };

fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn lookup() -> &'static u8 {
    let y = 3u8;
    let z = &y;
    let value = apply(0u8, |_| &CELL.value);
    check(*value + *z == 10);
    value
}

fn main() {
    check(*lookup() == 7);
}
