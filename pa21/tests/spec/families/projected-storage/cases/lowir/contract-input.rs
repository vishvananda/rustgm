// The definition's extra where clause on a family application follows from
// the declared `Self: 'b`: the element type outlives 'b through Self, and the
// size through its 'static supertrait.
trait Unsigned: 'static {}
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
