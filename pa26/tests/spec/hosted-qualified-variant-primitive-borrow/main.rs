fn index(value: &u8) -> u8 {
    match value {
        &<u8>::MIN => 1,
        &<u8>::MAX => 2,
        _ => 0,
    }
}

fn main() {
    let _ = 1 / ((index(&0) == 1 && index(&255) == 2) as u8);
}
