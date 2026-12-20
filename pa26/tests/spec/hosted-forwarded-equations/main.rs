use std::{
    marker::PhantomData,
    ops::{Add, Shl},
};
trait Source {
    type Item;
}
impl Source for u16 {
    type Item = u8;
}
trait Problem<I> {}
impl Problem<u16> for () {}
trait Parser<I> {
    type Output;
    type Error;
    fn read(self, input: I) -> Result<Self::Output, Self::Error>;
}
struct Number<T, E>(u8, PhantomData<(T, E)>);
impl<I: Source<Item = u8>, T, E: Problem<I>> Parser<I> for Number<T, E>
where
    T: Default + Shl<u8, Output = T> + Add<T, Output = T> + From<u8>,
{
    type Output = T;
    type Error = E;
    fn read(self, _: I) -> Result<T, E> {
        Ok((T::default() << 1u8) + T::from(self.0))
    }
}
fn supplied<I: Source<Item = u8>, T, E: Problem<I>>(n: u8) -> impl Parser<I, Output = T, Error = E>
where
    T: Default + Shl<u8, Output = T> + Add<T, Output = T> + From<u8>,
{
    Number(n, PhantomData)
}
fn forwarded<I: Source<Item = u8>, E: Problem<I>>() -> impl Parser<I, Output = u8, Error = E> {
    supplied(42)
}
fn main() {
    println!("{}", forwarded::<u16, ()>().read(0).unwrap());
}
