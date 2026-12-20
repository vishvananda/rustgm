trait Read<A> {
    type Output;
}

trait Reader:
    for<'a> Read<&'a Self, Output = Self> + for<'a> Read<&'a mut Self, Output = Self> + Sized
{
    type Base: Entry;
    fn read() -> u8 {
        Self::Base::read()
    }
}

trait Entry: Reader<Base = Self> {}

struct Source;
struct Leaf;

impl<'a> Read<&'a Leaf> for Leaf {
    type Output = Leaf;
}

impl<'a> Read<&'a Source> for Source {
    type Output = Source;
}

impl<'a> Read<&'a mut Source> for Source {
    type Output = Source;
}

impl<'a> Read<&'a mut Leaf> for Leaf {
    type Output = Leaf;
}

impl Reader for Source {
    type Base = Leaf;
}

impl Reader for Leaf {
    type Base = Leaf;
    fn read() -> u8 {
        17
    }
}

impl Entry for Leaf {}

fn main() {
    let _ = 1 / ((Source::read() == 17) as u8);
}
