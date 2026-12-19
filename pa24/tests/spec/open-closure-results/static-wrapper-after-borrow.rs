// An expected `Slot<U>` leaves `U` open in the same way: the closure's
// borrow of a static reaches the caller as `&'static u8`.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Cell {
    value: u8,
}

static CELL: Cell = Cell { value: 7 };

enum Slot<T> {
    Full(T),
    Empty,
}

fn first<U, F: FnMut() -> Slot<U>>(mut f: F) -> Slot<U> {
    f()
}

fn lookup() -> Slot<&'static u8> {
    let y = 3u8;
    let z = &y;
    let value = first(|| Slot::Full(&CELL.value));
    check(*z == 3);
    value
}

fn main() {
    match lookup() {
        Slot::Full(value) => check(*value == 7),
        Slot::Empty => check(false),
    }
    let empty: Slot<&u8> = first(|| Slot::Empty);
    if let Slot::Full(_) = empty {
        check(false);
    }
}
