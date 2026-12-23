trait Sample {}
impl Sample for u8 {}
struct Pixel<T: Sample> {
    value: T,
}

fn make<T>() -> T {
    loop {}
}
fn write() {
    let mut pixel: Pixel<_> = make();
    pixel.value = 7;
}
fn main() {}
