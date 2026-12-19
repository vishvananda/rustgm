// No impl here has an associated constant or type.
struct Level(u8);

impl Level {
    const fn raise(&self) -> u8 {
        self.0 + 1
    }
}

const NEXT: u8 = Level(3).raise();

struct Tag<const N: u8>;

impl Tag<NEXT> {
    fn number(&self) -> u8 {
        NEXT
    }
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(divisor: u8) -> u8 {
    1 / divisor
}

fn main() {
    check(Tag::<4>.number() == 4);
}
