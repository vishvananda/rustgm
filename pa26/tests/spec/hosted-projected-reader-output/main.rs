trait Reader<I> {
    type Output;
    fn read(&mut self, input: I) -> Self::Output;
}
impl<I, T, F> Reader<I> for F
where
    F: FnMut(I) -> T,
{
    type Output = T;
    fn read(&mut self, input: I) -> T {
        self(input)
    }
}
fn repeat<I, F: Reader<I>>(mut read: F) -> impl Reader<I, Output = Vec<F::Output>> {
    move |input| vec![read.read(input)]
}
fn once<I, F: Reader<I>>(mut read: F) -> impl Reader<I, Output = F::Output> {
    move |input| read.read(input)
}
fn length(s: &str) -> usize {
    s.len()
}
fn list(text: &str) -> Vec<usize> {
    repeat(length).read(text)
}
fn main() {
    let value = once(length).read("abcd");
    #[cfg(wrong)]
    let _: Vec<bool> = repeat(length).read("x");
    println!("{:?} {}", list("abc"), value);
}
