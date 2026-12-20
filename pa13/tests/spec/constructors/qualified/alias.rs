type Item = Side;

enum Side {
    Left,
    Right,
}

fn index(value: Side) -> u8 {
    match value {
        <Item>::Left => 1,
        <Item>::Right => 2,
    }
}

fn main() {
    let _ = 1 / ((index(Side::Left) == 1 && index(Side::Right) == 2) as u8);
}
