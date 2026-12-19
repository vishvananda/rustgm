use core::ops::Neg;

struct Number<T>(T);
impl<'a, T> Neg for &'a Number<T>
where
    &'a T: Neg,
{
    type Output = Number<<&'a T as Neg>::Output>;
    fn neg(self) -> Self::Output {
        Number(-&self.0)
    }
}

struct Units(i32);
impl Neg for &Units {
    type Output = i32;
    fn neg(self) -> i32 {
        -self.0
    }
}

fn main() {
    let value = Number(Units(42));
    let Number(answer) = -&value;
    assert_eq!(answer, -42);
    assert_eq!(value.0.0, 42);
}
