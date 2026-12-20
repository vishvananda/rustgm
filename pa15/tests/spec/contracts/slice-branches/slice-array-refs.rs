fn value(state: &u16, supplied: &[&u16], yes: bool) -> u16 {
    let fallback = [state];
    let chosen = if yes { supplied } else { &fallback };
    *chosen[0]
}
fn main() {
    let parts = [&13];
    let _ = 1 / ((value(&9, &parts, true) == 13 && value(&9, &parts, false) == 9) as i32);
}
