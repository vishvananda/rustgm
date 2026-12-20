enum Side {
    MIN,
    MAX,
}

fn index(value: Side) -> u8 {
    match value {
        <Side>::MIN => 1,
        <Side>::MAX => 2,
    }
}

fn main() {
    let _ = 1 / ((index(Side::MIN) == 1 && index(Side::MAX) == 2) as u8);
}
