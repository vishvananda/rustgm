struct Word(&'static str);

impl Word {
    fn matches(&self, label: &str) -> bool {
        self.0 == label
    }
}

trait Source {
    type Tail;
    fn tail(&self) -> Self::Tail;
}

impl<'a> Source for &'a [Word] {
    type Tail = &'a [Word];
    fn tail(&self) -> Self::Tail {
        *self
    }
}

impl Source for u8 {
    type Tail = u8;
    fn tail(&self) -> Self::Tail {
        *self
    }
}

trait Reader<I, O> {
    fn read(&mut self, input: &mut I) -> O;
}

impl<I, O, F: FnMut(&mut I) -> O> Reader<I, O> for F {
    fn read(&mut self, input: &mut I) -> O {
        self(input)
    }
}

impl<I, A, B, F: Reader<I, A>, G: Reader<I, B>> Reader<I, (A, B)> for (F, G) {
    fn read(&mut self, input: &mut I) -> (A, B) {
        (self.0.read(input), self.1.read(input))
    }
}

fn count(input: &mut &[Word]) -> usize {
    input.len()
}

fn rest<I: Source>(input: &mut I) -> I::Tail {
    input.tail()
}

fn scan<'a, O>(mut words: &'a [Word], mut reader: impl Reader<&'a [Word], O>) -> Option<O> {
    if words.is_empty() {
        return None;
    }
    Some(reader.read(&mut words))
}

fn last_label(input: &[Word]) -> Option<&'static str> {
    let (size, words) = scan(input, (count, rest))?;
    let label = ["one", "two", "three"]
        .into_iter()
        .find(|label| words[size - 1].matches(label));
    #[cfg(escape)]
    let _: &'static [Word] = words;
    label
}

fn main() {
    assert_eq!(last_label(&[Word("one"), Word("two")]), Some("two"));
    assert_eq!(last_label(&[Word("four")]), None);
    assert_eq!(last_label(&[]), None);
}
