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
fn forward<T>(input: T) -> T {
    input
}
fn keep(input: &'static u8) -> &'static u8 {
    Wrap(Wrap(|x| forward(x))).apply(input)
}
fn main() {
    let _ = 1 / ((*keep(&9) == 9) as u8);
}
