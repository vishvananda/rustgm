enum Cell {
    Empty,
    Full(i32),
}

fn main() {
    let mut input = Cell::Full(3);
    let ptr = &raw mut input;
    let cell = unsafe { &mut *ptr };
    let other = &mut *cell;
    if let Cell::Full(value) = cell {
        *value += 1;
    }
    *other = Cell::Empty;
}
