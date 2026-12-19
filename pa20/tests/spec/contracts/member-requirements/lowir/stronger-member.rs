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
    // `U: Length<T>` is not among the trait's clauses (E0276).
    fn widen<U>(self)
    where
        Self: Mapped<T, U>,
        Self::Len: Length<U>,
        U: Length<T>,
    {
    }
}
impl<T, U, N: Length<T>> Mapped<T, U> for Array<T, N> {}
fn main() {}
