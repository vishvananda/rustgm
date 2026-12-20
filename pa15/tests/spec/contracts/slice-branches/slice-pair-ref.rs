fn read(left: &[&u16], right: &[&u16], yes: bool) -> u16 {
    let chosen = if yes { left } else { right };
    *chosen[0]
}
fn main() {
    let left = [&13];
    let right = [&9];
    let _ = 1 / ((read(&left, &right, true) == 13 && read(&left, &right, false) == 9) as i32);
}
