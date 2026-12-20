fn fold<I, O, Init, Op, R>(
    input: &mut I,
    mut read: impl FnMut(&mut I) -> O,
    mut init: Init,
    mut op: Op,
) -> R
where
    Init: FnMut() -> R,
    Op: FnMut(R, O) -> R,
{
    op(init(), read(input))
}
fn word<'a>(input: &mut &'a str) -> &'a str {
    *input
}
fn parse(input: &mut &str) -> String {
    let words = fold(input, word, String::new, |mut label, word| {
        if !label.is_empty() {
            label.push(' ');
        }
        label.push_str(word);
        label
    });
    words
}
fn main() {
    assert_eq!(parse(&mut "abc"), "abc");
}
