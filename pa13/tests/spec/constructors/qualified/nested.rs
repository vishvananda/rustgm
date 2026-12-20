enum Side {
    Left,
    Right,
}

enum Pick {
    None,
    Some(Side),
}

fn index(value: Pick) -> u8 {
    match value {
        Pick::Some(<Side>::Left) => 1,
        Pick::Some(<Side>::Right) => 2,
        Pick::None => 0,
    }
}

fn main() {
    let _ = 1 / ((index(Pick::Some(Side::Left)) == 1) as u8);
    let _ = 1 / ((index(Pick::Some(Side::Right)) == 2) as u8);
    let _ = 1 / ((index(Pick::None) == 0) as u8);
}
