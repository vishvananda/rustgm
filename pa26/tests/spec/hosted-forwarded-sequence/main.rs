struct Data<T, N>(T, N);
impl<T, N: Default> From<T> for Data<T, N> {
    fn from(t: T) -> Self {
        Data(t, N::default())
    }
}
trait Sequence<T>: Sized {
    type Len;
    type Output: From<T>;
    fn reverse<B, U, F>(self, other: Data<B, Self::Len>, f: F) -> Mapped<Data<B, Self::Len>, B, U>
    where
        Self: Transform<T, U>,
        Data<B, Self::Len>: Transform<B, U>,
        F: FnMut(B, T) -> U;
}
trait Transform<T, U>: Sequence<T> {
    type Target: Sequence<U, Len = Self::Len>;
}
type Mapped<L, T, U> = <<L as Transform<T, U>>::Target as Sequence<U>>::Output;
trait Forward<T>: Sequence<T> {
    fn pair<B, Rhs, U, F>(self, rhs: Rhs, f: F) -> Mapped<Self, T, U>
    where
        Self: Transform<T, U>,
        Rhs: Transform<B, U, Target = Mapped<Self, T, U>> + Sequence<B, Len = Self::Len>,
        F: FnMut(T, B) -> U;
}
impl<T, N: Default> Sequence<T> for Data<T, N> {
    type Len = N;
    type Output = Self;
    fn reverse<B, U, F>(
        self,
        other: Data<B, Self::Len>,
        mut f: F,
    ) -> Mapped<Data<B, Self::Len>, B, U>
    where
        Self: Transform<T, U>,
        Data<B, Self::Len>: Transform<B, U>,
        F: FnMut(B, T) -> U,
    {
        From::from(f(other.0, self.0))
    }
}
impl<T, N: Default, U> Transform<T, U> for Data<T, N> {
    type Target = Data<U, N>;
}
impl<T, N: Default> Forward<T> for Data<T, N>
where
    Self: Sequence<T, Len = N>,
{
    fn pair<B, Rhs, U, F>(self, rhs: Rhs, f: F) -> Mapped<Self, T, U>
    where
        Self: Transform<T, U>,
        Rhs: Transform<B, U, Target = Mapped<Self, T, U>> + Sequence<B, Len = Self::Len>,
        F: FnMut(T, B) -> U,
    {
        // Here Data<T, Rhs::Len> and Self identify the same receiver.
        rhs.reverse(self, f)
    }
}
fn main() {
    let v = Data(2u8, 9u16).pair(Data(21i32, 9u16), |l, r| i32::from(l) * r);
    assert_eq!(v.0, 42);
}
