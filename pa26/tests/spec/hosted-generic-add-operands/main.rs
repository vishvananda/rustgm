use std::ops::Add;
fn combine<T: Add<U, Output = usize>, U>(x: T, y: U) -> usize {
    #[cfg(swapped)]
    let op = |a, b| b + a;
    #[cfg(not(swapped))]
    let op = |a, b| a + b;
    op(x, y)
}
fn main() {
    println!("{}", combine(19usize, 23usize));
}
