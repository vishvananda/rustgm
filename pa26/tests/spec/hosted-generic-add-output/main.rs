use std::ops::Add;
#[cfg(no_bound)]
fn combine<T>(x: T, y: T) -> T {
    (|a, b| a + b)(x, y)
}
#[cfg(no_output)]
fn combine<T: Add>(x: T, y: T) -> T {
    (|a, b| a + b)(x, y)
}
#[cfg(not(any(no_bound, no_output)))]
fn combine<T: Add<Output = T>>(x: T, y: T) -> T {
    (|a, b| a + b)(x, y)
}
fn main() {
    println!("{}", combine(19, 23));
}
