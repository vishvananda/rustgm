enum Result<T, E> {
    Ok(T),
    Err(E),
}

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

trait Source {
    type Item;
    fn next(self) -> Self::Item;
}

struct Map<I, F>(I, F);

impl<I, F, R> Source for Map<I, F>
where
    F: FnOnce(I) -> R,
{
    type Item = R;
    fn next(self) -> R {
        (self.1)(self.0)
    }
}

fn map<I, F, R>(value: I, f: F) -> Map<I, F>
where
    F: FnOnce(I) -> R,
{
    Map(value, f)
}

struct Val<E>(u8, Result<(), E>);

impl<E> Val<E> {
    fn new(value: u8) -> Self {
        Val(value, Result::Ok(()))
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

struct Pairs<I, E>(I, Result<(), E>);

impl<I: Source, E> Pairs<I, E>
where
    I::Item: Pair,
{
    fn new(input: I) -> Self {
        Pairs(input, Result::Ok(()))
    }
}
impl<I: Source, E> Entry for Pairs<I, E>
where
    I::Item: Pair,
    <I::Item as Pair>::Left: Read<E>,
    <I::Item as Pair>::Right: Read<E>,
{
    type Error = E;
    fn read(self) -> u8 {
        let (k, v) = self.0.next().split();
        k.get() + v.get()
    }
}

fn visit<M: Entry>(input: M) -> Result<u8, M::Error> {
    Result::Ok(input.read())
}
fn parse<E>(input: (u8, u8)) -> Result<u8, E> {
    visit(Pairs::new(map(input, |(k, v)| {
        (Val::<E>::new(k), Val::<E>::new(v))
    })))
}

fn main() {
    let n = match parse::<u32>((5, 12)) {
        Result::Ok(n) => n,
        Result::Err(_) => 0,
    };
    let _ = 1 / ((n == 17) as u8);
}
