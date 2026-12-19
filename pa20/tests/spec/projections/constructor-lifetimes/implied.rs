// The source argument implies that its projected referent outlives 'a.
trait Make {
    fn new() -> Self;
}
trait Items<'a> {
    type Source;
    type Extras;
}
struct Reader<'a, T: Items<'a>> {
    source: &'a T::Source,
    extras: T::Extras,
}
impl<'a, T: Items<'a>> Reader<'a, T> {
    fn new(source: &'a T::Source) -> Self
    where
        T::Extras: Make,
    {
        Reader {
            source,
            extras: Make::new(),
        }
    }
}
struct Tokens;
impl<'a> Items<'a> for Tokens {
    type Source = u8;
    type Extras = u8;
}
impl Make for u8 {
    fn new() -> Self {
        9
    }
}
fn main() {
    let input = 33u8;
    let reader = Reader::<Tokens>::new(&input);
    let _ = 1 / ((*reader.source + reader.extras == 42) as u8);
}
