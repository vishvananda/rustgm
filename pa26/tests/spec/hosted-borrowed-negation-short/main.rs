use core::ops::Neg;
struct Number<T>(T);
impl<'a, T: 'static> Neg for &'a Number<T>
where
    &'static T: Neg,
{
    type Output = Number<<&'static T as Neg>::Output>;
    fn neg(self) -> Self::Output {
        Number(-&self.0)
    }
}
fn main() {}
