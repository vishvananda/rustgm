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

struct Mapped<F>(F);

impl<F> Mapped<F> {
    fn run<I: Source, R>(mut self, input: &mut I) -> R
    where
        F: FnMut((u8, I::Tail)) -> R,
    {
        (self.0)(input.split())
    }
}

fn get(input: &mut &u8) -> u8 {
    Mapped(|(value, _)| value).run(input)
}

fn main() {
    let a = 9u8;
    let _ = 1 / ((get(&mut &a) == 9) as u8);
}
