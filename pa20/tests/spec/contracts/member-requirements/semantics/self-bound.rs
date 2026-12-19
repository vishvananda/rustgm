trait Length<T> {
    type Storage;
}
struct Array<T, N: Length<T>>(T, N);
trait Sequence<T>: Sized {
    type Len: Length<T>;
    fn zip_with<B, U>(self, other: Array<B, Self::Len>)
    where
        Array<B, Self::Len>: Sequence<B, Len = Self::Len> + Mapped<B, U>,
        Self: Mapped<T, U>,
        Self::Len: Length<B> + Length<U>;
}
trait Mapped<T, U>: Sequence<T>
where
    Self::Len: Length<U>,
{
    type Output: Sequence<U, Len = Self::Len>;
}
// generic-array 0.14's `inverted_zip`. `Self: Mapped<T, U>` repeats the
// implementation's header through `Mapped`'s supertrait, so the trait's
// clauses keep `<Array<T, N> as Sequence<T>>::Len` abstract, while the
// implementation's `Self::Len` is its `N`. The clause `Len = Self::Len`
// and `Mapped`'s own clause on `Self::Len` reach the same member.
impl<T, N: Length<T>> Sequence<T> for Array<T, N> {
    type Len = N;
    fn zip_with<B, U>(self, other: Array<B, Self::Len>)
    where
        Array<B, Self::Len>: Sequence<B, Len = Self::Len> + Mapped<B, U>,
        Self: Mapped<T, U>,
        Self::Len: Length<B> + Length<U>,
    {
    }
}
impl<T, U, N> Mapped<T, U> for Array<T, N>
where
    N: Length<T> + Length<U>,
{
    type Output = Array<U, N>;
}
struct Two;
impl<T> Length<T> for Two {
    type Storage = (T, T);
}
fn main() {
    Array(1u8, Two).zip_with::<u16, u32>(Array(2u16, Two));
}
