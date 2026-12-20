trait Storage {
    type Item;
}
struct Bucket<S, A = <S as Storage>::Item>
where
    S: Storage<Item = A>,
{
    data: S,
    first: A,
}
impl<S, A> Bucket<S>
where
    S: Storage<Item = A>,
{
    fn first(&mut self) -> &mut A {
        &mut self.first
    }
}
struct Numbers;
impl Storage for Numbers {
    type Item = u32;
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let mut b = Bucket {
        data: Numbers,
        first: 42u32,
    };
    if *b.first() != 42 {
        let _ = fail(0);
    }
}
