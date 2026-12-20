fn pick<T: Copy, U, F: FnOnce() -> U, G: FnOnce(T) -> U>(
    right: T,
    yes: bool,
    left: F,
    other: G,
) -> U {
    if yes { left() } else { other(right) }
}
fn add<'a>(left: &'a u16, right: &'a u16, yes: bool) -> &'a u16 {
    let local = 15;
    let (state, extra) = pick(right, yes, || (&local, 2), |state| (state, 0));
    state
}
fn main() {}
