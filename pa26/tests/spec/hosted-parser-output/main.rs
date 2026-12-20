use std::marker::PhantomData;

trait Source {
    type Part;
    fn take(&mut self) -> Self::Part;
}

impl<'a> Source for &'a str {
    type Part = &'a str;
    fn take(&mut self) -> Self::Part {
        let value = &self[..1];
        *self = &self[1..];
        value
    }
}

trait Parser<I, O>: Sized {
    fn run(&mut self, input: &mut I) -> O;

    fn map<F, R>(self, f: F) -> Mapper<Self, F, I, O>
    where
        F: FnMut(O) -> R,
    {
        Mapper(self, f, PhantomData)
    }
}

impl<I, O, F: FnMut(&mut I) -> O> Parser<I, O> for F {
    fn run(&mut self, input: &mut I) -> O {
        self(input)
    }
}

impl<I, A, B, P: Parser<I, A>, Q: Parser<I, B>> Parser<I, (A, B)> for (P, Q) {
    fn run(&mut self, input: &mut I) -> (A, B) {
        (self.0.run(input), self.1.run(input))
    }
}

struct Mapper<P, F, I, O>(P, F, PhantomData<(I, O)>);

impl<I, O, P: Parser<I, O>, F: FnMut(O) -> R, R> Parser<I, R> for Mapper<P, F, I, O> {
    fn run(&mut self, input: &mut I) -> R {
        (self.1)(self.0.run(input))
    }
}

fn part<I: Source>() -> impl Parser<I, I::Part> {
    |input: &mut I| input.take()
}

fn first(input: &mut &str) -> u8 {
    input.as_bytes()[0]
}

#[cfg(not(mapped))]
fn parse(input: &mut &str) -> u8 {
    let (byte, token) = (first, part()).run(input);
    #[cfg(escape)]
    let _: &'static str = token;
    assert_eq!(token, "a");
    byte
}

#[cfg(mapped)]
fn parse(input: &mut &str) -> u8 {
    (first, part::<&str>()).map(|(byte, _)| byte).run(input)
}

fn main() {
    let text = String::from("abc");
    let mut input = text.as_str();
    assert_eq!(parse(&mut input), b'a');
    assert_eq!(input, "bc");
}
