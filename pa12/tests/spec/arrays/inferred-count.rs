fn pair() -> [u8; 2] {
    let values: [_; _] = [7, 11];
    values
}

fn main() {
    let _ = 1 / ((pair()[1] == 11) as u8);
}
