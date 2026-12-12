trait Test<'a> {}
impl<'a> Test<'a> for fn(&u8) -> bool {}
struct Split<F>(F);
impl<F: for<'a> Test<'a>> Split<F> {
    fn new(f: F) -> Self {
        Self(f)
    }
}
trait Mention {
    fn new() -> u16;
}
fn predicate(_: &u8) -> bool {
    true
}
fn split<F: for<'a> Test<'a>>(f: F) -> Split<F> {
    Split::new(f)
}
fn main() {
    let _ = split(predicate as fn(&u8) -> bool);
}
