// Returning the record would expose the outer closure’s local.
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
fn test<'a>(by: &'a u8) -> Along<'a> {
    let change = Part(by);
    call(|| {
        let dealt = 41u8;
        let (_, mut with) = call(|| (0u8, build(change)));
        with.dealt = &dealt;
        with
    })
}
fn main() {
    let _ = test(&1);
}
