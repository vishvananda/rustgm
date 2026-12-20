trait Reader<I, O> {
    fn read(&mut self, input: &mut I) -> Result<O, ()>;
}

impl<I, O, F> Reader<I, O> for F
where
    F: FnMut(&mut I) -> Result<O, ()>,
{
    fn read(&mut self, input: &mut I) -> Result<O, ()> {
        self(input)
    }
}

fn take<'a>(input: &mut &'a str) -> Result<&'a str, ()> {
    let (head, tail) = input.split_at(1);
    *input = tail;
    Ok(head)
}

fn first(input: &mut &str) -> Result<String, ()> {
    let word = take.read(input)?;
    Ok(word.to_ascii_lowercase())
}

#[cfg(escape)]
fn escape(input: &mut &str) -> Result<&'static str, ()> {
    let word = take.read(input)?;
    Ok(word)
}

fn main() {
    let text = String::from("AB");
    let mut rest = text.as_str();
    assert_eq!(first(&mut rest).unwrap(), "a");
    assert_eq!(rest, "B");
}
