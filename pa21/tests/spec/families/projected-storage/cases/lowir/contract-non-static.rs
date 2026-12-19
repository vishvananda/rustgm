// Without the 'static supertrait, the declared `Self: 'b` says nothing about
// the size, so the definition's where clause is stricter than the trait's.
trait Unsigned {}
trait Size: Unsigned {
    type Storage<T>;
}

struct Array<T, U: Size>(U::Storage<T>);

trait Window<M> {
    type Part<'b>
    where
        Self: 'b;
}

impl<T, N, M> Window<M> for Array<T, N>
where
    N: Size,
    M: Size,
{
    type Part<'b>
        = &'b Array<T, M>
    where
        Self: 'b,
        <M as Size>::Storage<T>: 'b;
}

fn main() {}
