fn apply<F: Fn(u8) -> u16 + Fn(u16) -> u16>(f: F, x: u8) -> F::Output {
    f(x)
}
fn main() {}
