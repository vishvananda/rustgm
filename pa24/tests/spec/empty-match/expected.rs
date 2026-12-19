enum Empty {}
enum Maybe<T> { Some(T), None }
fn map<T, U, F: FnOnce(T) -> U>(item: Maybe<T>, f: F) -> Maybe<U> {
    match item {
        Maybe::Some(value) => Maybe::Some(f(value)),
        Maybe::None => Maybe::None,
    }
}
fn check(key: Maybe<Empty>) -> u32 {
    let _: Maybe<u32> = map(key, |impossible| match impossible {});
    42
}
fn main() {
    let _ = 1 / ((check(Maybe::None) == 42) as u32);
}
