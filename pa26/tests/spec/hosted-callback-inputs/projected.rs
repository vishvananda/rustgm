trait Source {
    type Slice;
    fn take(&mut self) -> Self::Slice;
}
impl<'a> Source for &'a str {
    type Slice = &'a str;
    fn take(&mut self) -> Self::Slice {
        let text = *self;
        *self = "";
        text
    }
}
trait Reader<I, O, E> {
    fn read(&mut self, input: &mut I) -> Result<O, E>;
}
impl<I, O, E, F> Reader<I, O, E> for F
where
    F: FnMut(&mut I) -> Result<O, E>,
{
    fn read(&mut self, input: &mut I) -> Result<O, E> {
        self(input)
    }
}
trait Problem<I> {}
struct Failure;
impl<I> Problem<I> for Failure {}
fn rest<I: Source, E: Problem<I>>(input: &mut I) -> Result<I::Slice, E> {
    Ok(input.take())
}
fn trimmed<'a>(input: &mut &'a str) -> Result<&'a str, Failure> {
    let text = rest.read(input)?;
    Ok(text.trim())
}
fn main() {
    let text = String::from(" row ");
    let mut input = text.as_str();
    assert_eq!(trimmed(&mut input).ok(), Some("row"));
    assert_eq!(input, "");
}
