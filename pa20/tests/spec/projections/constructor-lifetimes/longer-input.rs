// An input that lives longer than the stored borrow can be shortened.
trait Make {
    fn new() -> Self;
}
trait Items<'a> {
    type Source: 'a;
    type Extras;
}
struct Reader<'a, T: Items<'a>> {
    source: &'a T::Source,
    extras: T::Extras,
}
impl<'a, T: Items<'a>> Reader<'a, T> {
    fn new<'b: 'a>(source: &'b T::Source) -> Self
    where
        T::Extras: Make,
    {
        Self::with(source, Make::new())
    }
    fn with(source: &'a T::Source, extras: T::Extras) -> Self {
        Reader { source, extras }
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
