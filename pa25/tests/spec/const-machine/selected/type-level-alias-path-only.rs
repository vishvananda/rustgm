struct Range<const MIN: i32>;
impl<const MIN: i32> Range<MIN> {
    fn min(&self) -> i32 {
        MIN
    }
}

struct Ranged<const MIN: i32, const MAX: i32>(i32);

impl<const MIN: i32, const MAX: i32> Ranged<MIN, MAX> {
    const fn new_static<const VALUE: i32>() -> Self {
        Self(VALUE)
    }

    const fn get(self) -> i32 {
        self.0
    }
}

type Whole = Ranged<-5, 5>;
type Zero = Range<{ Whole::new_static::<0>().get() }>;

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(divisor: u8) -> u8 {
    1 / divisor
}

fn main() {
    let zero: Zero = Range::<0>;
    check(zero.min() == 0);
}
