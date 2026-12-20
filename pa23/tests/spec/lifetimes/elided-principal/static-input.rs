trait Seed<'de> {
    fn value(&self) -> u8;
}

impl<'de> Seed<'de> for u8 {
    fn value(&self) -> u8 {
        *self
    }
}

struct Factory {
    visit: fn(&mut dyn Seed) -> u8,
}

fn visit(seed: &mut dyn Seed<'static>) -> u8 {
    seed.value()
}

fn main() {
    let factory = Factory { visit };
    let mut n = 42u8;
    if (factory.visit)(&mut n) != 42 {
        fail(0);
    }
}

fn fail(value: u8) -> u8 {
    1 / value
}
