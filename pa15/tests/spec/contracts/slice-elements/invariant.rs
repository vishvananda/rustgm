fn cursor<'a>(input: &mut &'a [&'a u8]) -> u8 {
    *input[0]
}
fn read(words: &mut &[&u8]) -> u8 {
    cursor(words)
}
fn main() {}
