fn apply<F: Fn(u8, u16) -> u16>(f: F, x: u8) -> F::Output {
    f(x, 9)
}
fn main() {
    let _ = 1 / ((apply(|a, b| a as u16 + b, 6) == 15) as u8);
}
