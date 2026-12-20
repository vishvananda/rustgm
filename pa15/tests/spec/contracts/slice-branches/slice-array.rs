struct Part<'a> {
    key: &'a u16,
}
fn value(state: &u16, supplied: &[Part<'_>], yes: bool) -> u16 {
    let fallback = [Part { key: state }];
    let chosen = if yes { supplied } else { &fallback };
    *chosen[0].key
}
fn main() {
    let parts = [Part { key: &13 }];
    let _ = 1 / ((value(&9, &parts, true) == 13 && value(&9, &parts, false) == 9) as i32);
}
