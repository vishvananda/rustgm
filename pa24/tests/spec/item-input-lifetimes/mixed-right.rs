fn use_pair<T>(x: &u8, y: T, f: impl Fn(&u8, T) -> &u8) -> u8 {
    *f(x, y)
}
fn right<'a, 'b>(_x: &'a u8, y: &'b u8) -> &'b u8 {
    y
}
fn run(x: &u8, y: &u8) -> u8 {
    use_pair(x, y, right)
}
fn main() {
    let _ = 1 / ((run(&4, &5) == 4) as u8);
}
