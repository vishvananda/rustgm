fn id<T>(x: T) -> T {
    x
}
fn main() {
    let a: u8;
    [a] = id([1u8, 2]);
}
