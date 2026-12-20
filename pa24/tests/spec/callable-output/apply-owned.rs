fn apply<F: Fn(u8) -> u16>(f: F, x: u8) -> F::Output {
    f(x)
}
fn main() {
    let _ = 1 / ((apply(|a| a as u16 + 1, 6) == 7) as u8);
}
