trait Sample {}
impl Sample for u8 {}
struct Pixel<T: Sample> {
    value: T,
}

impl Sample for u16 {}
fn main() {
    let _pixel = Pixel { value: 4 };
}
