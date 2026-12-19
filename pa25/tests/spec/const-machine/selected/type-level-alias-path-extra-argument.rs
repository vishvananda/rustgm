struct Range<const MIN: i32>;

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
type Zero = Range<{ Whole::new_static::<0, 1>().get() }>;

fn main() {
    let _: Zero = Range::<0>;
}
