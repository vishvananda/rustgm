use std::ops::Add;
macro_rules! scalar {
    ($left:expr,$right:expr,$op:expr) => {
        $right[0][0] = $op($left, $right[0][0])
    };
}
trait Number: Add<Output = Self> + Copy {}
impl Number for i32 {}
fn combine<T: Number, const N: usize>(x: T, mut y: [[T; N]; N]) -> T {
    scalar!(x, y, |a, b| a + b);
    y[0][0]
}
fn main() {
    println!("{}", combine(19, [[23, 0], [0, 0]]));
}
