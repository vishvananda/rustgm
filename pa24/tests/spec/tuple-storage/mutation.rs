// The borrow stored in the record prevents a conflicting write.
struct Part<'a>(&'a u8);
struct Along<'a> {
    dealt: &'a u8,
    change: Part<'a>,
}
fn build<'a>(change: Part<'a>) -> Along<'a> {
    Along { dealt: &0, change }
}
fn call<T, F: FnOnce() -> T>(f: F) -> T {
    f()
}
fn test<'a>(by: &'a u8) -> u8 {
    let change = Part(by);
    call(|| {
        let mut dealt = 41u8;
        let (_, mut with) = call(|| (0u8, build(change)));
        with.dealt = &dealt;
        dealt = 2;
        *with.dealt + *with.change.0
    })
}
fn main() {
    let _ = 1 / ((test(&1) == 42) as u8);
}
