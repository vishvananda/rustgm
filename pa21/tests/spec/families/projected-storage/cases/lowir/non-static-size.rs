// Without the 'static supertrait, nothing proves that the projected size
// argument outlives 'a, so the impl's associated type is not well formed.
trait Unsigned {}
trait Size: Unsigned {
    type Storage<T>;
}
trait Divide<M> {
    type Output;
}
type Quot<A, B> = <A as Divide<B>>::Output;

struct Array<T, U: Size>(U::Storage<T>);

trait Split<M> {
    type Part;
}

impl<'a, T, N, M> Split<M> for &'a Array<T, N>
where
    N: Size + Divide<M>,
    M: Size,
    Quot<N, M>: Size,
{
    type Part = &'a Array<T, Quot<N, M>>;
}

fn main() {}
