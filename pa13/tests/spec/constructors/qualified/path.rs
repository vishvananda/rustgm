enum Side {
    Left,
    Right,
}

fn index(value: Side) -> u8 {
    match value {
        <Side>::Inner::Left => 1,
        <Side>::Right => 2,
    }
}

fn main() {
    let _ = 1 / ((index(Side::Left) == 1 && index(Side::Right) == 2) as u8);
}
