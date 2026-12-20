struct Part<'a> {
    key: &'a u16,
}
fn read(left: &[Part<'_>], right: &[Part<'_>], yes: bool) -> u16 {
    let chosen = match yes {
        true => left,
        false => right,
    };
    *chosen[0].key
}
fn main() {
    let left = [Part { key: &13 }];
    let right = [Part { key: &9 }];
    let _ = 1 / ((read(&left, &right, true) == 13 && read(&left, &right, false) == 9) as i32);
}
