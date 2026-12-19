trait Length<T> {
    type Storage;
}
struct Array<T, N: Length<T>>(T, N);
trait Sequence<T>: Sized {
    type Len: Length<T>;
    fn widen<U>(self)
    where
        Self::Len: Length<U>;
}
// The implementation repeats the trait's clause. Its `Self::Len` is the
// selected `N`; the trait's clause, instantiated at the implementation,
// names `<Array<T, N> as Sequence<T>>::Len`.
impl<T, N: Length<T>> Sequence<T> for Array<T, N> {
    type Len = N;
    fn widen<U>(self)
    where
        Self::Len: Length<U>,
    {
    }
}
fn main() {}
