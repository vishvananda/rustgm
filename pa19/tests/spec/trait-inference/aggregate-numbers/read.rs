trait Sample {}
impl Sample for u8 {}
struct Pixel<T: Sample> {
    value: T,
}

fn make<T>() -> T {
    loop {}
}

fn inspect() {
    let pixel: Pixel<_> = make();
    let _sum = pixel.value + 1;
}

fn main() {}
