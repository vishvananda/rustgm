fn combine(first: &'static [u8], second: &'static [u8]) -> u8 {
    let local = [22u8];
    let mut slots = [first, second];
    slots[1] = &local as &[u8];
    slots[0][0] + slots[1][0]
}
fn main() {
    let value = combine(&[20, 30], &[]);
    let _ = 1 / ((value == 42) as u8);
}
