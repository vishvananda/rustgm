trait Mode {
    type Value<T>;
    fn wrap<T>(value: T) -> Self::Value<T>;
}
struct Emit;
impl Mode for Emit {
    type Value<T> = T;
    fn wrap<T>(value: T) -> T {
        value
    }
}
trait Input {
    type Item;
}
impl Input for u8 {
    type Item = u8;
}
trait Find<T> {}
impl Find<u8> for u8 {}
trait Error<I> {}
impl<I> Error<I> for () {}
enum Answer<I, E> {
    Ok(I),
    Err(E),
}
trait Parser<I> {
    type Output;
    type Error;
    fn process<M: Mode>(
        &mut self,
        i: I,
    ) -> Answer<M::Value<Self::Output>, (Self::Error, M::Value<Self::Error>)>;
}
enum Filter<T, E> {
    Use(T),
    Fail(E),
}
impl<I, T, E> Parser<I> for Filter<T, E> {
    type Output = I;
    type Error = E;
    fn process<M: Mode>(
        &mut self,
        i: I,
    ) -> Answer<M::Value<Self::Output>, (Self::Error, M::Value<Self::Error>)> {
        Answer::Ok(M::wrap(i))
    }
}
fn filter<T, I: Input, E: Error<I>>(arr: T) -> impl Parser<I, Output = I, Error = E>
where
    T: Find<I::Item>,
{
    Filter::<T, E>::Use(arr)
}
fn make<T, I: Input, E: Error<I>>(arr: T) -> impl FnMut(I) -> Answer<I, (E, E)>
where
    T: Find<I::Item>,
{
    let mut parser = filter(arr);
    move |i: I| parser.process::<Emit>(i)
}
fn main() {
    let mut parser = make::<u8, u8, ()>(0);
    match parser(42) {
        Answer::Ok(42) => {}
        _ => {
            let _ = fail(0);
        }
    }
}
fn fail(n: u8) -> u8 {
    1 / n
}

impl<I, O, E: Copy, F: FnMut(I) -> Answer<O, E>> Parser<I> for F {
    type Output = O;
    type Error = E;
    fn process<M: Mode>(
        &mut self,
        i: I,
    ) -> Answer<M::Value<Self::Output>, (Self::Error, M::Value<Self::Error>)> {
        match self(i) {
            Answer::Ok(item) => Answer::Ok(M::wrap(item)),
            Answer::Err(e) => Answer::Err((e, M::wrap(e))),
        }
    }
}
