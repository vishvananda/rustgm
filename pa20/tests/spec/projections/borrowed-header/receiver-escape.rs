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
impl<'a, S, A> Compare<Probe> for &'a Row<S>
where
    S: Storage<Item = A>,
{
    fn test(&self, other: &Probe) -> bool {
        let _: &'static A = &self.first;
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
    if !(&value).test(&Probe) {
        let _ = fail(0);
    }
}
