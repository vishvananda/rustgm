fn escape(base: &'static [u8]) -> &'static [u8] {
    let local = [42u8];
    let mut slots = [base];
    slots[0] = &local as &[u8];
    slots[0]
}
fn main() {
    let _ = escape(&[]);
}
