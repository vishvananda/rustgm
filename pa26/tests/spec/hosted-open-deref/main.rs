use std::ops::{Deref, DerefMut};
trait Store {
    type Item;
}
struct Owned<T>(T);
impl<T> Store for Owned<T> {
    type Item = T;
}
struct Buffer<A, D> {
    first: A,
    dim: D,
}
struct Row<S: Store<Item = A>, D, A = <S as Store>::Item> {
    contents: S,
    buffer: Buffer<A, D>,
}
type Array<A, D> = Row<Owned<A>, D>;
trait Dimension {}
struct Dim;
impl Dimension for Dim {}
impl<S: Store, D> Deref for Row<S, D> {
    type Target = Buffer<S::Item, D>;
    fn deref(&self) -> &Self::Target {
        &self.buffer
    }
}
trait Writable {}
#[cfg(not(missing_mut))]
impl<A> Writable for Owned<A> {}
impl<S: Store + Writable, D: Dimension> DerefMut for Row<S, D> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.buffer
    }
}
struct View<'a, A, D>(&'a mut A, &'a D);
impl<A, D: Dimension> Buffer<A, D> {
    fn view_mut(&mut self) -> View<'_, A, D> {
        View(&mut self.first, &self.dim)
    }
}
impl<A: Copy, D: Dimension> Array<A, D> {
    fn parts(dim: D, a: A) -> Self {
        Self {
            contents: Owned(a),
            buffer: Buffer { first: a, dim },
        }
    }
}
fn seed<T: Default>() -> T {
    T::default()
}
fn need<A, D>(input: A, result: &mut View<A, D>) {
    *result.0 = input;
}
fn build<A: Copy + Default>(value: A) -> Array<A, Dim> {
    let x = seed();
    let mut c;
    {
        c = Array::parts(Dim, x);
    }
    #[cfg(not(wrong))]
    need(value, &mut c.view_mut());
    #[cfg(wrong)]
    need(0u16, &mut c.view_mut());
    c
}
fn main() {
    println!("{}", build(42u32).buffer.first);
}
