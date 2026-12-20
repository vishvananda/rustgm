trait Byte {}
impl Byte for u16 {}
fn id<T: Byte>(x: T) -> T {
    x
}
fn use_ptr(f: fn(u8) -> u8) -> u8 {
    f(7)
}
fn main() {
    let x = use_ptr(id as _);
    let _ = 1 / ((x == 7) as u8);
}
