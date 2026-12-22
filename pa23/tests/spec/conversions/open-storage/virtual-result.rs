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

fn read(values: &Values) -> u16 {
    (values as &dyn Sample<_>).sample()
}

fn main() {
    let _ = 1 / ((read(&Values) == 513) as u8);
}
