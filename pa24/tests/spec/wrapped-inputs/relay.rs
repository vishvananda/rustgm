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

fn relay<I, F: Action<I>>(f: F) -> impl Action<I, Output = F::Output> {
    f
}

fn driver<I, O, F: Action<I, Output = O>>(f: F) -> impl Action<I, Output = O> {
    f
}

fn same(input: &u8) -> &u8 {
    input
}

fn nested(input: &u8) -> &u8 {
    driver(relay(same)).apply(input)
}

fn main() {
    let _ = 1 / ((*nested(&7) == 7) as u8);
}
