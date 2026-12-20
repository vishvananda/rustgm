trait Storage {
    type Item;
}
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
impl<'a, S, A> Compare<&'a mut Row<S>> for Probe
where
    S: Storage<Item = A>,
{
    fn test(&self, other: &&'a mut Row<S>) -> bool {
        true
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let mut value = Row {
        data: Numbers,
        first: 42u32,
    };
    if !Probe.test(&&mut value) {
        let _ = fail(0);
    }
}
