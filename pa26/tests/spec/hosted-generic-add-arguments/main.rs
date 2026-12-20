use std::ops::Add;
fn get<T>(x: T) -> T {
    x
}
fn combine<T: Add<Output = T> + Copy>(x: T, y: T) -> T {
    (|a, b| a + b)(get(x), get(y))
}
fn main() {
    println!("{}", combine(19, 23));
}
