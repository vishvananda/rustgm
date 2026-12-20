enum Side {
    Left,
    Right,
}

fn index(value: Side) -> u8 {
    match value {
        <Side>::Left | <Side>::Right => 1,
    }
}

fn main() {
    let _ = 1 / ((index(Side::Left) == 1 && index(Side::Right) == 1) as u8);
}
