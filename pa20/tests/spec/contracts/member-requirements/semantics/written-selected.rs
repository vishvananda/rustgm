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
// Without a Self bound the trait's clause normalizes at the implementation,
// so writing the selected `N` in place of `Self::Len` meets it too.
impl<T, N: Length<T>> Sequence<T> for Array<T, N> {
    type Len = N;
    fn widen<U>(self)
    where
        N: Length<U>,
    {
    }
}
fn main() {}
