trait Parse<I, O, E> {
    fn parse(&mut self, input: &mut I) -> Parsed<O, E>;
}
impl<I, O, E, F: FnMut(&mut I) -> Parsed<O, E>> Parse<I, O, E> for F {
    fn parse(&mut self, input: &mut I) -> Parsed<O, E> {
        self(input)
    }
}

enum Detail<C = u8> {
    Empty,
    Known(C),
}
impl<C> Detail<C> {
    fn new() -> Self {
        Self::Empty
    }
}
enum Parsed<T, E> {
    Found(T),
    Failed(E),
}
fn step<'p>(amount: &'p u8) -> impl Parse<u8, u8, Detail> + 'p {
    move |input: &mut u8| {
        if *input < *amount {
            return Parsed::Failed(Detail::<u16>::new());
        }
        *input -= *amount;
        Parsed::Found(*input)
    }
}
fn main() {
    let mut value = 44;
    let n = match step(&2).parse(&mut value) {
        Parsed::Found(n) => n,
        Parsed::Failed(_) => 0,
    };
    let _ = 1 / ((n == 42) as u8);
    let failed = match step(&43).parse(&mut value) {
        Parsed::Failed(Detail::Empty) => 1,
        _ => 0,
    };
    let _ = 1 / failed;
}
