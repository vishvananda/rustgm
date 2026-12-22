trait Sample<T> {
    fn sample(&self) -> T;
}

struct Values;

impl Sample<u8> for Values {
    fn sample(&self) -> u8 {
        4
    }
}

impl Sample<u16> for Values {
    fn sample(&self) -> u16 {
        513
    }
}

fn main() {
    let _ = (&Values as &dyn Sample<_>).sample();
}
