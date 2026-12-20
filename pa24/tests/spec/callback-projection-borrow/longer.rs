trait Source {
    type Item;
    fn get(&mut self) -> Spare<Self::Item>;
}

struct Input<'a>(&'a u8);

impl<'a> Source for Input<'a> {
    type Item = &'a u8;
    fn get(&mut self) -> Spare<Self::Item> {
        Spare::Full(self.0)
    }
}

struct Mapped<I, F>(I, F);

impl<I: Source, F: FnMut(I::Item) -> B, B> Source for Mapped<I, F> {
    type Item = B;
    fn get(&mut self) -> Spare<B> {
        match self.0.get() {
            Spare::Full(x) => Spare::Full((self.1)(x)),
            Spare::Empty => Spare::Empty,
        }
    }
}

fn map<I: Source, F: FnMut(I::Item) -> B, B>(x: I, f: F) -> Mapped<I, F> {
    Mapped(x, f)
}

trait Unpack {
    type Output;
    type Inner: Source<Item = Self::Output>;
    fn unpack(self) -> Self::Inner;
}

struct Wrap<T>(T);

impl<T: Copy> Source for Wrap<T> {
    type Item = T;
    fn get(&mut self) -> Spare<T> {
        Spare::Full(self.0)
    }
}

impl<T: Copy> Unpack for Wrap<T> {
    type Output = T;
    type Inner = Wrap<T>;
    fn unpack(self) -> Wrap<T> {
        self
    }
}

enum Spare<T> {
    Empty,
    Full(T),
}

struct Flat<I: Source<Item: Unpack>>(I, Spare<<I::Item as Unpack>::Inner>);

impl<I: Source<Item: Unpack<Inner = U, Output = U::Item>>, U: Source> Source for Flat<I> {
    type Item = U::Item;
    fn get(&mut self) -> Spare<Self::Item> {
        match self.0.get() {
            Spare::Full(x) => x.unpack().get(),
            Spare::Empty => Spare::Empty,
        }
    }
}

fn flatten<I: Source>(x: I) -> Flat<I>
where
    I::Item: Unpack,
{
    Flat(x, Spare::Empty)
}

fn pass(x: &u8) -> Wrap<&u8> {
    Wrap(x)
}

fn first(n: &u8) -> Spare<&'static u8> {
    let it = map(Input(n), pass);
    flatten(it).get()
}

fn main() {
    let n = 7;
    let value = match first(&n) {
        Spare::Full(x) => *x,
        Spare::Empty => 0,
    };
    let _ = 1 / ((value == 7) as i32);
}
