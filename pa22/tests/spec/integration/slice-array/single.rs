fn pick(base: &'static [u8], change: bool) -> u8 {
    let local = [42u8];
    let mut slots = [base];
    if change {
        slots[0] = &local as &[u8];
    }
    match slots[0] {
        [value] => *value,
        _ => 0,
    }
}
fn main() {
    let ok = pick(&[2, 3], true) == 42 && pick(&[4], false) == 4;
    let _ = 1 / (ok as u8);
}
