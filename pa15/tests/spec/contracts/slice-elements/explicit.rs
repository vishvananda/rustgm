fn cursor<'a>(input: &mut &'a [&'a u8]) -> u8 {
    *input[1]
}
fn read(words: &[&u8]) -> u8 {
    let mut rest: &[&u8] = &*words;
    cursor(&mut rest)
}
fn main() {
    let first = 1;
    let last = 42;
    let _ = 1 / ((read(&[&first, &last]) == 42) as u8);
}
