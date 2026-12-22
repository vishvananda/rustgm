trait Allowed {}
impl Allowed for u8 {}
impl Allowed for u16 {}

struct Cell<T: Allowed>(u8, Option<T>);

impl<T: Allowed> Cell<T> {
    fn empty() -> Self {
        Cell(3, None)
    }

    fn check(&self, _value: T) {}
}

trait Count {
    fn bump(&mut self) -> u8;
}

impl<T: Allowed> Count for Cell<T> {
    fn bump(&mut self) -> u8 {
        self.0 += 1;
        self.0
    }
}

fn main() {
    let mut cell = Cell::empty();
    let counter: &mut dyn Count = &mut cell;
    let count = counter.bump();
    cell.check(false);
    let _ = 1 / ((count == 4 && cell.0 == 4) as u8);
}
