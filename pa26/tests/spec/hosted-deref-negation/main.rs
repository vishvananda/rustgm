use std::ops::{Deref, Neg};
trait Store {
    type Item;
}
struct Owned<A>(A);
impl<A> Store for Owned<A> {
    type Item = A;
}
struct Buffer<A> {
    first: A,
}
struct Row<S: Store<Item = A>, A = <S as Store>::Item> {
    data: S,
    buffer: Buffer<A>,
}
type Array<A> = Row<Owned<A>>;
impl<S: Store> Deref for Row<S> {
    type Target = Buffer<S::Item>;
    fn deref(&self) -> &Self::Target {
        &self.buffer
    }
}
impl<'a, A> Neg for &'a Buffer<A>
where
    &'a A: 'a + Neg<Output = A>,
{
    type Output = A;
    fn neg(self) -> A {
        (&self.first).neg()
    }
}
#[cfg(not(escape))]
impl<'a, A, S> Neg for &'a Row<S>
where
    &'a A: 'a + Neg<Output = A>,
    S: Store<Item = A>,
{
    type Output = A;
    fn neg(self) -> A {
        (&**self).neg()
    }
}
#[cfg(escape)]
impl<'a, A, S> Neg for &'a Row<S>
where
    &'static A: Neg<Output = A>,
    A: 'static,
    S: Store<Item = A>,
{
    type Output = A;
    fn neg(self) -> A {
        (&**self).neg()
    }
}
fn main() {
    let a = Array {
        data: Owned(7i32),
        buffer: Buffer { first: 42i32 },
    };
    println!("{}", (&a).neg());
}
