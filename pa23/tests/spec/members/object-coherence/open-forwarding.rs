// The reference forwards Called only if the object implements it.
// An open argument I cannot turn Parse into Called.
trait Called<A> {}
trait Parse<I> {
    fn tag(&self) -> u8;
}

impl<T: ?Sized + Called<A>, A> Called<A> for &mut T {}
impl<I, F: Called<(I,)>> Parse<I> for F {
    fn tag(&self) -> u8 {
        1
    }
}
impl<I> Parse<I> for &mut dyn Parse<I> {
    fn tag(&self) -> u8 {
        2
    }
}

struct Basic;
impl Called<(u8,)> for Basic {}

fn tag<P: Parse<u8>>(parser: P) -> u8 {
    parser.tag()
}

fn main() {
    let mut parser = Basic;
    let object: &mut dyn Parse<u8> = &mut parser;
    let _ = 1 / ((tag(Basic) == 1 && tag(object) == 2) as u8);
}
