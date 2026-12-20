use std::marker::PhantomData;

trait Source {
    type Tail;
    fn end(&self) -> Self::Tail;
}

impl<'a> Source for &'a str {
    type Tail = &'a str;
    fn end(&self) -> Self::Tail {
        &self[self.len()..]
    }
}

trait Parser<I, O>: Sized {
    fn read(&mut self, input: &mut I) -> Option<O>;

    fn map<F: FnMut(O) -> T, T>(self, f: F) -> Mapped<Self, F, I, O> {
        Mapped(self, f, PhantomData)
    }
}

struct Mapped<P, F, I, O>(P, F, PhantomData<(I, O)>);

impl<I, O, F: FnMut(O) -> T, T, P: Parser<I, O>> Parser<I, T> for Mapped<P, F, I, O> {
    fn read(&mut self, input: &mut I) -> Option<T> {
        Some((self.1)(self.0.read(input)?))
    }
}

impl<I, F: FnMut(&mut I) -> Option<O>, O> Parser<I, O> for F {
    fn read(&mut self, input: &mut I) -> Option<O> {
        self(input)
    }
}

impl<I, S: Parser<I, O>, R: Parser<I, T>, O, T> Parser<I, (O, T)> for (S, R) {
    fn read(&mut self, input: &mut I) -> Option<(O, T)> {
        Some((self.0.read(input)?, self.1.read(input)?))
    }
}

fn tail<I: Source>(input: &mut I) -> Option<I::Tail> {
    Some(input.end())
}

fn literal<'a>(needle: &'static str) -> impl Parser<&'a str, &'a str> {
    move |input: &mut &'a str| {
        let (prefix, rest) = input.split_at_checked(needle.len())?;
        if prefix != needle {
            return None;
        }
        *input = rest;
        Some(prefix)
    }
}

fn find<'a, O, P: Parser<&'a str, O>, F: Fn() -> P>(mut input: &'a str, make: F) -> Option<O> {
    make().read(&mut input)
}

fn split<'a, O, P: Parser<&'a str, O>, F: Fn() -> P + Copy>(
    text: &'a str,
    start: usize,
    make: F,
) -> Option<(&'a str, O)> {
    let suffix = text.get(start..)?;
    let value = find(suffix, || (make(), tail).map(|(value, _)| value))?;
    Some((&text[..start], value))
}

#[cfg(escape)]
fn escape(text: &str) -> &'static str {
    split(text, 2, || literal("!")).unwrap().1
}

fn main() {
    let text = String::from("ab!");
    assert_eq!(split(&text, 2, || literal("!")), Some(("ab", "!")));
    assert_eq!(split(&text, 0, || literal("!")), None);
}
