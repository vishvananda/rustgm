trait Seed {
    const START: Self;
}

struct Cell<T>(T);

impl Seed for Cell<u8> {
    const START: Self = Cell(3);
}

impl Seed for Cell<u16> {
    const START: Self = Cell(300);
}

fn byte(cell: Cell<u8>) -> u8 {
    cell.0
}

fn main() {
    let value = byte(<Cell<_> as Seed>::START);
    let other = <Cell<_> as Seed>::START;
    let word: Cell<u16> = other;
    let _ = 1 / ((value == 3 && word.0 == 300) as u8);
}
