fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
enum Maybe<T> {
    Some(T),
    None,
}
fn make(
    mut f: impl FnMut(u8) -> Maybe<u8>,
    mut fold: impl FnMut(u8, u8) -> u8,
) -> impl FnMut(u8, u8) -> u8 {
    move |acc, item| match f(item) {
        Maybe::Some(x) => fold(acc, x),
        Maybe::None => acc,
    }
}
fn code(value: u8) -> u8 {
    let mut run = make(
        move |item| {
            check(item == 1 || item == 0);
            match item {
                0 => Maybe::None,
                _ => Maybe::Some(value),
            }
        },
        |_acc, x| {
            check(x == 7);
            x
        },
    );
    let first = run(3, 1);
    check(first == 7);
    let second = run(9, 0);
    check(second == 9);
    second
}

fn main() {
    check(code(7) == 9);
}
