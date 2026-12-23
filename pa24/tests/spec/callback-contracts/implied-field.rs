struct Reader<'a, T, F: Fn(&'a T) -> u8>(&'a T, F);

fn main() {
    let byte = 42u8;
    let reader = Reader(&byte, |value: &u8| *value);
    let _ = 1 / ((reader.1)(reader.0) == 42) as u8;
}
