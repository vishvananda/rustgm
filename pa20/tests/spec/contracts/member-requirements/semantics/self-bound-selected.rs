trait Length<T> {
    type Storage;
}
struct Array<T, N: Length<T>>(T, N);
trait Sequence<T>: Sized {
    type Len: Length<T>;
    fn widen<U>(self)
    where
        Self: Mapped<T, U>,
        Self::Len: Length<U>;
}
trait Mapped<T, U>: Sequence<T> {}
impl<T, N: Length<T>> Sequence<T> for Array<T, N> {
    type Len = N;
    // `Self: Mapped<T, U>` implies this implementation's own trait, which
    // keeps the trait's `Self::Len` abstract. The selected `N` written in
    // its place is not among the trait's clauses (E0276).
    fn widen<U>(self)
    where
        Self: Mapped<T, U>,
        N: Length<U>,
    {
    }
}
impl<T, U, N: Length<T>> Mapped<T, U> for Array<T, N> {}
fn main() {}
