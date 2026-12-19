struct Ranged<const MIN: i32, const MAX: i32>(i32);

impl<const MIN: i32, const MAX: i32> Ranged<MIN, MAX> {
    fn new_static<const VALUE: i32>() -> Self {
        Self(VALUE)
    }

    fn get(self) -> i32 {
        self.0
    }
}

type Whole = Ranged<-5, 5>;

fn main() {
    let _ = Whole::get::<1>(Whole::new_static::<0>());
}
