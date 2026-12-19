trait Length<T> {
    type Storage;
}

struct Array<T, N: Length<T>>(T, N);

trait Sequence<T>: Sized {
    type Len: Length<T>;
    fn zip_with<U>(self, _other: Self::Len)
    where
        Self: Mapped<T, U>,
        Self::Len: Length<U>;
}

trait Mapped<T, U>: Sequence<T> {}

impl<T, N: Length<T>> Sequence<T> for Array<T, N> {
    type Len = N;
    fn zip_with<U>(self, _other: Self::Len)
    where
        Self::Len: Length<U>,
    {
    }
}

impl<T, U, N: Length<T>> Mapped<T, U> for Array<T, N> {}

fn main() {}
