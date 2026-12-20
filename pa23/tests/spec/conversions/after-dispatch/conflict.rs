trait Count {
    type Item;
    fn count(&self) -> u32;
}
struct First;
impl Count for First {
    type Item = u32;
    fn count(&self) -> u32 {
        40
    }
}
enum Maybe<T> {
    Empty,
    Some(T),
}
impl<T> Count for Maybe<T> {
    type Item = T;
    fn count(&self) -> u32 {
        2
    }
}
fn sum(first: &dyn Count<Item = u32>) -> u32 {
    let a = first.count();
    let second = Maybe::Empty;
    let b: &dyn Count<Item = u32> = &second;
    let _: Maybe<u8> = second;
    a + b.count()
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if sum(&First) != 42 {
        let _ = fail(0);
    }
}
