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

fn main() {
    let _: Cell<u32> = <Cell<_> as Seed>::START;
}
