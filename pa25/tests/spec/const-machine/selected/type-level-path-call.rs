struct Range<const MIN: i32>;
impl<const MIN: i32> Range<MIN> {
    fn min(&self) -> i32 {
        MIN
    }
}

type Days = Range<{ Date::MIN.day() }>;
type Offset = Range<{ Date::step() }>;

struct Buffer {
    bytes: [u8; Date::MAX.width()],
}

fn following() -> Range<{ Date::NEXT.day() }> {
    Range
}

fn shifted() -> Range<{ Date::SHIFTED.day() }> {
    Range
}

struct Date(i32);

impl Date {
    const MIN: Self = Self::new(1);
    const MAX: Self = Date::from_parts(1, 2);
    const NEXT: Self = Self::MIN.later(Self::step());
    const SHIFTED: Self = Self::shift(Self::MAX, Range);

    const fn new(day: i32) -> Self {
        Self(day)
    }

    const fn from_parts(base: i32, offset: i32) -> Self {
        Self::new(base + offset)
    }

    const fn day(self) -> i32 {
        self.0
    }

    const fn width(&self) -> usize {
        self.0 as usize
    }

    const fn shift(self, _: Offset) -> Self {
        Self::new(self.0 + 4)
    }
}

impl Date {
    const fn step() -> i32 {
        1
    }

    const fn later(self, days: i32) -> Self {
        Self::new(self.0 + days)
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
    check(shifted().min() == 7);
    let offset: Offset = Range::<1>;
    check(offset.min() == 1);
    let buffer = Buffer { bytes: [7; 3] };
    check(buffer.bytes[2] == 7);
}
