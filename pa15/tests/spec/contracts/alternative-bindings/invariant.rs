fn pick<'a, 'b>(left: &mut &'a u8, right: &mut &'b u8, flag: bool) -> u8 {
    match (left, right, flag) {
        (_, value, true) | (value, _, false) => **value,
    }
}
fn main() {
    let mut a = &2;
    let mut b = &42;
    let n = pick(&mut a, &mut b, true);
    let _ = 1 / ((n == 42) as u8);
}
