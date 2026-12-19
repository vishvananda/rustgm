struct Range<const MIN: i32>;
impl<const MIN: i32> Range<MIN> {
    fn min(&self) -> i32 {
        MIN
    }
}

type Days = Range<{ Date::MIN.day() }>;

struct Buffer {
    bytes: [u8; Date::MAX.width()],
}

fn following() -> Range<{ Date::MIN.next().day() }> {
    Range
}

struct Date(i32);

impl Date {
    const MIN: Self = Self(1);
    const MAX: Self = Self(3);

    const fn day(self) -> i32 {
        self.0
    }

    const fn next(self) -> Self {
        Self(self.0 + 1)
    }

    const fn width(&self) -> usize {
        self.0 as usize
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
    let days: Days = Range::<1>;
    check(days.min() == 1);
    check(following().min() == 2);
    let buffer = Buffer { bytes: [7; 3] };
    check(buffer.bytes[2] == 7);
}
