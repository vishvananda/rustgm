trait Channel {}
impl Channel for u8 {}
struct Pixel<T: Channel>(T);
fn make<T>() -> T {
    loop {}
}
fn check() {
    let p: Pixel<_> = make();
    match p {
        Pixel(7) => {}
        _ => {}
    }
}
fn main() {}
