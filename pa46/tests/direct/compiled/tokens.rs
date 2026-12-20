pub struct Tokens<'a, T> {
    pub data: &'a [T],
}

pub trait Stream {
    type Token;
    fn next(&mut self) -> Option<Self::Token>;
}

impl<'a, T> Stream for Tokens<'a, T> {
    type Token = &'a T;
    fn next(&mut self) -> Option<Self::Token> {
        let (first, rest) = self.data.split_first()?;
        self.data = rest;
        Some(first)
    }
}

pub trait Parser<I, O, E> {
    fn parse_next(&mut self, input: &mut I) -> Result<O, E>;
}

impl<I: Stream, O, E, F: FnMut(&mut I) -> Result<O, E>> Parser<I, O, E> for F {
    fn parse_next(&mut self, input: &mut I) -> Result<O, E> {
        self(input)
    }
}

pub fn token<I: Stream, E: Default>(input: &mut I) -> Result<I::Token, E> {
    input.next().ok_or_else(E::default)
}
