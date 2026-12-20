fn pick<T: Copy, U, F: FnOnce() -> U, G: FnOnce(T) -> U>(
    right: T,
    yes: bool,
    left: F,
    other: G,
) -> U {
    if yes { left() } else { other(right) }
}
fn add(left: &u16, right: &u16, yes: bool) -> u16 {
    let ((state,), extra) = pick(right, yes, || ((left,), 2), |state| ((state,), 0));
    *state + extra
}
fn main() {
    let _ = 1 / ((add(&1, &4, true) == 3 && add(&1, &4, false) == 4) as i32);
}
