fn pick<T: Copy, U, F: FnOnce() -> U, G: FnOnce(T) -> U>(
    right: T,
    yes: bool,
    left: F,
    other: G,
) -> U {
    if yes { left() } else { other(right) }
}
fn add<'a>(left: &u16, right: &'a u16, yes: bool) -> &'a u16 {
    let (state, extra) = pick(right, yes, || (left, 2), |state| (state, 0));
    state
}
fn main() {}
