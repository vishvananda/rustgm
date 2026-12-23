trait Channel {}
impl Channel for u8 {}
struct Pixel<T: Channel>(T);
fn main() {
    let _write = |mut p: Pixel<_>| {
        p.0 = 7;
    };
}
