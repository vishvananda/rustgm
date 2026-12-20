trait Source {
    type Tail;
    fn split(&mut self) -> (u8, Self::Tail);
}

impl<'a> Source for &'a u8 {
    type Tail = &'a u8;
    fn split(&mut self) -> (u8, Self::Tail) {
        (**self, *self)
    }
}

enum Marker<T> {
    Empty,
    Full(T),
}

struct Mapped<I, O, R, F>(F, Marker<(I, O, R)>);

trait Parser<I, O>: Sized {
    fn run(&mut self, input: &mut I) -> O;

    fn map<F: FnMut(O) -> R, R>(self, f: F) -> Mapped<I, O, R, F> {
        Mapped(f, Marker::Empty)
    }
}

struct Split;

impl<I: Source> Parser<I, (u8, I::Tail)> for Split {
    fn run(&mut self, input: &mut I) -> (u8, I::Tail) {
        input.split()
    }
}

impl<I, O, R, F> Parser<I, R> for Mapped<I, O, R, F>
where
    Split: Parser<I, O>,
    F: FnMut(O) -> R,
{
    fn run(&mut self, input: &mut I) -> R {
        (self.0)(Split.run(input))
    }
}

#[cfg(not(escape))]
fn get<'a>(input: &mut &'a u8) -> &'a u8 {
    Split.map(|(_, tail)| tail).run(input)
}

#[cfg(escape)]
fn get<'a, 'b>(input: &mut &'a u8) -> &'b u8 {
    Split.map(|(_, tail)| tail).run(input)
}
fn main() {
    let a = 9u8;
    let _ = 1 / ((*get(&mut &a) == 9) as u8);
}
