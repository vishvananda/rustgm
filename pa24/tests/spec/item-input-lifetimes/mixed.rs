fn use_pair<T>(x: &u8, y: T, f: impl Fn(&u8, T) -> &u8) -> u8 {
    *f(x, y)
}
fn left<'a, 'b>(x: &'a u8, _y: &'b u8) -> &'a u8 {
    x
}
fn run(x: &u8, y: &u8) -> u8 {
    use_pair(x, y, left)
}
fn main() {
    let _ = 1 / ((run(&4, &5) == 4) as u8);
}
