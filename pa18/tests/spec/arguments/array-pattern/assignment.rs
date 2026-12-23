fn make<T>() -> T {
    loop {}
}
fn inferred() {
    let x: u8;
    [x] = make();
}
struct Row<T>(T);
fn nested() {
    let n: u16;
    Row([n]) = make();
}
fn id<T>(x: T) -> T {
    x
}
fn main() {
    let a: u8;
    let b: u8;
    [a, b] = id([3, 4]);
    let _check = 1 / ((a == 3 && b == 4) as u8);
}
