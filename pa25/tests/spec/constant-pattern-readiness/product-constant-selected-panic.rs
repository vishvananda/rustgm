#[derive(PartialEq, Eq)]
struct P(u8);

const ONE: P = P(1);

const fn divide(p: P, divisor: u8) -> u8 {
    match p {
        ONE => 1,
        _ => 1 / divisor,
    }
}

// `P(5)` is not `ONE`, so the second arm divides by zero.
const SELECTED: u8 = divide(P(5), 0);

fn main() {
    let _ = SELECTED;
}
