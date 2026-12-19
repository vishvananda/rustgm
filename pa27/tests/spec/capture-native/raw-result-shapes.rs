// The open result may be the whole type `U`, one argument of an expected
// `Option<U>`, or a tuple or nested closure result that fills `U`.
struct Cell {
    value: u8,
}

fn apply<U, F: FnMut() -> U>(mut f: F) -> U {
    f()
}

fn first<U, F: FnMut() -> Option<U>>(mut f: F) -> Option<U> {
    f()
}

fn option(pointer: *mut Cell) -> u8 {
    let y = 1u8;
    let z = &y;
    match first(|| Some(unsafe { &mut (*pointer).value })) {
        Some(value) => {
            *value += *z;
            *value
        }
        None => 0,
    }
}

fn tuple(pointer: *mut Cell) -> u8 {
    let y = 1u8;
    let z = &y;
    let (value, step) = apply(|| (unsafe { &mut (*pointer).value }, 1u8));
    *value += step + *z;
    *value
}

fn nested(pointer: *mut Cell) -> u8 {
    let y = 1u8;
    let z = &y;
    let value = apply(|| apply(|| unsafe { &mut (*pointer).value }));
    *value += *z;
    *value
}

fn main() {
    let mut cell = Cell { value: 4 };
    check(option(&mut cell) == 5);
    check(tuple(&mut cell) == 7);
    check(nested(&mut cell) == 8);
}
