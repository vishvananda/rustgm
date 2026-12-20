struct Cursor<'v, F> {
    visit: &'v mut F,
}

impl<'a, F: FnMut(&u8, &'a u8, &[u8])> Cursor<'_, F> {
    fn walk(&mut self, value: &'a u8) {
        (self.visit)(&2, value, &[7u8]);
    }
}

#[cfg(not(short_input))]
fn walk<'a>(value: &'a u8, mut visit: impl FnMut(&u8, &'a u8, &[u8])) {
    Cursor { visit: &mut visit }.walk(value);
}

#[cfg(short_input)]
fn walk<'a>(value: &u8, mut visit: impl FnMut(&u8, &'a u8, &[u8])) {
    Cursor { visit: &mut visit }.walk(value);
}

#[cfg(wrong_output)]
fn wrong<'a>(value: &'a u8, mut visit: impl FnMut(&u8, &'a u8, &[u8]) -> u8) {
    Cursor { visit: &mut visit }.walk(value);
}

fn main() {
    let data = 6u8;
    let mut seen = 0;
    walk(&data, |tag, value, path| seen = *tag + *value + path[0]);
    assert_eq!(seen, 15);
}
