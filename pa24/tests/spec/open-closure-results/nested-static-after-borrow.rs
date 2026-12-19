// An inner closure's result fills the outer closure's open result, which in
// turn fills the caller's: each closure numbers its lifetimes in its own frame.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Cell {
    value: u8,
}

static CELL: Cell = Cell { value: 7 };

fn apply<U, F: FnMut() -> U>(mut f: F) -> U {
    f()
}

fn lookup() -> &'static u8 {
    let y = 3u8;
    let z = &y;
    let value = apply(|| {
        let w = 1u8;
        let v = &w;
        check(*v == 1);
        apply(|| &CELL.value)
    });
    check(*z == 3);
    value
}

fn main() {
    check(*lookup() == 7);
}
