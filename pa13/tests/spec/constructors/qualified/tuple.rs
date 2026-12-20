enum Side {
    Left(u8),
    Right,
}

fn index(value: Side) -> u8 {
    match value {
        <Side>::Left(n) => n,
        <Side>::Right => 2,
    }
}

fn main() {
    let _ = 1 / ((index(Side::Left(1)) == 1 && index(Side::Right) == 2) as u8);
}
