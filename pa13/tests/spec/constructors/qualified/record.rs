enum Side {
    Left { x: u8 },
    Right,
}

fn index(value: Side) -> u8 {
    match value {
        <Side>::Left { x } => x,
        <Side>::Right => 2,
    }
}

fn main() {
    let _ = 1 / ((index(Side::Left { x: 1 }) == 1 && index(Side::Right) == 2) as u8);
}
