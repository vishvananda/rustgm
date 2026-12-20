trait Parse {
    type Output;
    fn parse(self) -> Self::Output;
}

trait Adapter {
    fn value(self) -> u16;
}

impl<F: Adapter> Parse for F {
    type Output = u16;

    fn parse(self) -> u16 {
        self.value()
    }
}

enum Parser<T> {
    Empty,
    Value(T),
}

trait Item {}

impl Item for u16 {}

impl<T: Item> Parse for Parser<T> {
    type Output = T;

    fn parse(self) -> T {
        match self {
            Parser::Value(v) => v,
            Parser::Empty => loop {},
        }
    }
}

fn empty() -> impl Parse<Output = u8> {
    Parser::Empty
}

fn main() {
    let _ = empty();
    if Parser::Value(42u16).parse() != 42 {
        fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
