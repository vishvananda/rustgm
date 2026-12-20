fn cursor<'a>(input: &mut &'a [&'a u8]) -> u8 {
    *input[1]
}
fn read(words: &[&'static u8]) -> u8 {
    let mut rest = words;
    cursor(&mut rest)
}
fn main() {
    let _ = 1 / ((read(&[&1, &42]) == 42) as u8);
}
