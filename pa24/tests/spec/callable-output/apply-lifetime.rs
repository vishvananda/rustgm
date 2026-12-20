fn apply<'a, F: Fn(&'a u8) -> &'a u8>(f: F, x: &'a u8) -> F::Output {
    f(x)
}
fn main() {
    let n = 7u8;
    let _ = 1 / ((*apply(|x| x, &n) == 7) as u8);
}
