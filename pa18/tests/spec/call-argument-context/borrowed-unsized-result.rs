fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn id<T>(x: T) -> T {
    x
}
fn count(values: &[u8]) -> u8 {
    match values {
        [first, .., last] => *first + *last,
        [only] => *only,
        [] => 0,
    }
}
fn bump(values: &mut [u8]) -> u8 {
    match values {
        [first, ..] => {
            *first += 1;
            *first
        }
        [] => 0,
    }
}
fn same(text: &str) -> bool {
    match text {
        "ab" => true,
        _ => false,
    }
}
fn main() {
    // `[u8]` is only a hint for the borrowed call: its own argument gives
    // `T = [u8; 2]`, and `&[u8; 2]` unsizes at the argument.
    check(count(&id([7u8, 9])) == 16);
    // Unsuffixed elements take `u8` from that coercion.
    check(count(&id([7, 1, 2])) == 9);
    let wide: &[u8] = &id([4, 5]);
    check(count(wide) == 9);
    check(bump(&mut id([1u8, 2])) == 2);
    let c = true;
    check(count(&{ id([3u8]) }) == 3);
    check(count(&if c { id([1u8, 2]) } else { [3, 4] }) == 3);
    check(count(&match c {
        true => id([5u8]),
        false => [6],
    }) == 5);
    // `T = &str`, and `&&str` derefs to `&str`.
    check(same(&id("ab")));
}
