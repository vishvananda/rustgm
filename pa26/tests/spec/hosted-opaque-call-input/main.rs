trait Action<I> {
    type Output;
    fn apply(self, input: I) -> Self::Output;
}

impl<I, O, F: FnMut(I) -> O> Action<I> for F {
    type Output = O;
    fn apply(mut self, input: I) -> O {
        self(input)
    }
}

struct Wrap<F>(F);

impl<I, O, F: Action<I, Output = O>> Action<I> for Wrap<F> {
    type Output = O;
    fn apply(self, input: I) -> O {
        self.0.apply(input)
    }
}

trait Endomorphism<I>: Fn(I) -> I {}
impl<I, F: Fn(I) -> I> Endomorphism<I> for F {}

fn identity<I>() -> impl Fn(I) -> I {
    |input| input
}

fn relay<I, F: Action<I>>(f: F) -> impl Action<I, Output = F::Output> {
    f
}

fn driver<I, O, F: Action<I, Output = O>>(f: F) -> impl Action<I, Output = O> {
    f
}

fn same(input: &u8) -> &u8 {
    input
}

fn direct(input: &u8) -> &u8 {
    identity().apply(input)
}

fn wrapped(input: &u8) -> &u8 {
    let f = identity();
    Wrap(&f).apply(input)
}

fn nested(input: &u8) -> &u8 {
    driver(relay(same)).apply(input)
}

#[cfg(short)]
fn escape(input: &u8) -> &'static u8 {
    identity().apply(input)
}

fn main() {
    let value = 7;
    println!("{} {} {}", direct(&value), wrapped(&value), nested(&value));
}
