enum Cell {
    Empty,
    Full(i32),
}

fn main() {
    let mut input = [Cell::Full(3), Cell::Full(8)];
    let ptr = &raw mut input;
    let slots = unsafe { &mut *ptr };
    let (mut first, mut second) = (0, 0);
    let mut output = [&mut first, &mut second];
    let mut index = 0;
    while index < 2 {
        let cell = &mut slots[index];
        match cell {
            Cell::Full(value) => output[index] = value,
            Cell::Empty => return,
        }
        index += 1;
    }
    *output[0] += 1;
    *output[1] -= 1;
    verify(*output[0] == 4 && *output[1] == 7);
}

fn verify(ok: bool) {
    let _ = 1 / (ok as u8);
}
