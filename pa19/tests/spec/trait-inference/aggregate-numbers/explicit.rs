trait Sample {}
impl Sample for u8 {}
struct Pixel<T: Sample> {
    value: T,
}

fn main() {
    let _pixel = Pixel { value: 4u16 };
}
