trait Flow {
    type Item: Send;
    fn next(&self) -> Self::Item;
}

struct Map<I, F>(I, F);

impl<I, F, R> Flow for Map<I, F>
where
    I: Flow,
    F: Fn(I::Item) -> R,
    R: Send,
{
    type Item = F::Output;
    fn next(&self) -> Self::Item {
        (self.1)(self.0.next())
    }
}

struct Number;
impl Flow for Number {
    type Item = u8;
    fn next(&self) -> u8 {
        40
    }
}
#[cfg(missing)]
struct NotSend<I, F>(I, F);
#[cfg(missing)]
impl<I: Flow, F: Fn(I::Item) -> R, R> Flow for NotSend<I, F> {
    type Item = F::Output;
    fn next(&self) -> Self::Item {
        (self.1)(self.0.next())
    }
}
fn main() {
    let map = Map(Number, |x: u8| x as u16 + 2);
    assert_eq!(map.next(), 42u16);
}
