fn return_second<'s, T>(first: &u8, pair: T, f: impl Fn(&u8, T) -> &'s u8) -> &'s u8 {
    f(first, pair)
}
fn right<'a, 'b>(_x: &'a u8, y: &'b u8) -> &'b u8 {
    y
}
fn run<'s>(x: &u8, y: &'s u8) -> &'s u8 {
    return_second(x, y, right)
}
fn main() {
    let _ = 1 / ((*run(&4, &5) == 5) as u8);
}
