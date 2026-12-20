use std::marker::PhantomData;

trait Pair {
    type Left;
    type Right;
    fn split(self) -> (Self::Left, Self::Right);
}
impl<A, B> Pair for (A, B) {
    type Left = A;
    type Right = B;
    fn split(self) -> (A, B) {
        self
    }
}

struct Val<E>(u8, PhantomData<E>);
impl<E> Val<E> {
    fn new(value: u8) -> Self {
        Val(value, PhantomData)
    }
}
trait Read<E> {
    fn get(self) -> u8;
}
impl<E> Read<E> for Val<E> {
    fn get(self) -> u8 {
        self.0
    }
}

trait Entry {
    type Error;
    fn read(self) -> u8;
}

struct Pairs<I, E>(I, PhantomData<E>);
impl<I: Iterator, E> Pairs<I, E>
where
    I::Item: Pair,
{
    fn new(input: I) -> Self {
        Pairs(input, PhantomData)
    }
}
impl<I: Iterator, E> Entry for Pairs<I, E>
where
    I::Item: Pair,
    <I::Item as Pair>::Left: Read<E>,
    <I::Item as Pair>::Right: Read<E>,
{
    type Error = E;
    fn read(mut self) -> u8 {
        let (k, v) = self.0.next().unwrap().split();
        k.get() + v.get()
    }
}

fn visit<M: Entry>(input: M) -> Result<u8, M::Error> {
    Ok(input.read())
}
fn parse<E>(input: Vec<(u8, u8)>) -> Result<u8, E> {
    #[cfg(not(wrong))]
    let mapped = input.into_iter().map(|(k, v)| (Val::new(k), Val::new(v)));
    #[cfg(wrong)]
    let mapped = input
        .into_iter()
        .map(|(k, v)| (Val::new(k), Val::<u16>::new(v)));
    visit(Pairs::new(mapped))
}

fn main() {
    assert_eq!(parse::<u32>(vec![(5, 12)]), Ok(17));
}
