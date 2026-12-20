use std::ops::Add;
fn combine<T: Add<Output = T> + Copy, const N: usize>(x: &[T], y: &[[T; N]; N]) -> T {
    (|a, b| a + b)(x[0], y[0][0])
}
fn main() {
    println!("{}", combine(&[19], &[[23, 0], [0, 0]]));
}
