enum Maybe<T> {
    Some(T),
    None,
}
struct Entry<'a, T> {
    key: &'a u8,
    value: Maybe<T>,
}
fn apply<T, R, F: FnOnce(T) -> R>(input: T, f: F) -> R {
    f(input)
}
fn first(pair: &[u8; 2]) -> &u8 {
    &pair[0]
}
fn read(pair: &[u8; 2]) -> Entry<'_, u16> {
    let key = first(pair);
    let empty = |_: &u8| {
        apply(key, |key| Entry {
            key,
            value: Maybe::None,
        })
    };
    let lookup = |i: &u8| apply(i, |argument| empty(argument));
    lookup(&0)
}
fn main() {
    let item = read(&[42, 9]);
    let _ = 1 / ((*item.key == 42) as u8);
}
