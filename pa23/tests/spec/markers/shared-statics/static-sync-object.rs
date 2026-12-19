trait Shape {
    fn sides(&self) -> u8;
}

struct Square;

impl Shape for Square {
    fn sides(&self) -> u8 {
        4
    }
}

struct Raw(*const u8);

unsafe impl Sync for Raw {}

struct Shared {
    raw: Raw,
    count: u8,
}

static SHAPE: &(dyn Shape + Sync) = &Square;
static SHARED: Shared = Shared {
    raw: Raw(0 as *const u8),
    count: 3,
};

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(divisor: u8) -> u8 {
    1 / divisor
}

fn main() {
    static COUNT: u8 = 2;
    check(SHAPE.sides() == 4);
    check(SHARED.count + COUNT == 5);
    check(SHARED.raw.0 as usize == 0);
}
