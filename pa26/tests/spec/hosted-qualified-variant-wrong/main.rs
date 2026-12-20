fn read(input: &Option<u8>) -> u8 {
    match input {
        <Option<u16>>::None => 0,
        Some(value) => *value,
    }
}

fn main() {
    assert_eq!(read(&Some(7)), 7);
    assert_eq!(read(&None), 0);
}
