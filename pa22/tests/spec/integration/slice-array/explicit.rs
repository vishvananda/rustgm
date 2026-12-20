fn change(base: &'static [u8]) -> u8 {
    let local = [42u8];
    let mut slots: [&'static [u8]; 2] = [base, base];
    slots[0] = &local as &[u8];
    slots[0][0]
}
fn main() {
    let _ = change(&[]);
}
