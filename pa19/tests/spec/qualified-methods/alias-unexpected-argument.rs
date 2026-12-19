struct Ranged<const MIN: i32, const MAX: i32>(i32);

impl<const MIN: i32, const MAX: i32> Ranged<MIN, MAX> {
    fn new_static<const VALUE: i32>() -> Self {
        Self(VALUE)
    }
}

type Whole = Ranged<-5, 5>;

fn main() {
    let _ = Whole::<1>::new_static::<0>();
}
