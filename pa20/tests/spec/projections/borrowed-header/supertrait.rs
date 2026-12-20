trait Storage {
    type Item;
}
trait Read: Storage {}
impl Read for Numbers {}
struct Row<S, A = <S as Storage>::Item>
where
    S: Storage<Item = A>,
{
    data: S,
    first: A,
}
trait Compare<R> {
    fn test(&self, other: &R) -> bool;
}
struct Numbers;
impl Storage for Numbers {
    type Item = u32;
}
struct Probe;
impl<'a, S, A> Compare<&'a Row<S>> for Probe
where
    S: Read<Item = A>,
{
    fn test(&self, other: &&'a Row<S>) -> bool {
        true
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let value = Row {
        data: Numbers,
        first: 42u32,
    };
    if !Probe.test(&&value) {
        let _ = fail(0);
    }
}
