// Without the 'static supertrait, nothing proves that the projected size
// argument outlives 'b, so the generic associated type definition is not
// well formed.
trait Unsigned {}
trait Size: Unsigned {
    type Storage<T>;
}
trait Divide<M> {
    type Output;
}
type Quot<A, B> = <A as Divide<B>>::Output;

struct Array<T, U: Size>(U::Storage<T>);

trait Window<M> {
    type Part<'b>
    where
        Self: 'b;
}

impl<T, N, M> Window<M> for Array<T, N>
where
    N: Size + Divide<M>,
    M: Size,
    Quot<N, M>: Size,
{
    type Part<'b>
        = &'b Array<T, Quot<N, M>>
    where
        Self: 'b;
}

fn main() {}
