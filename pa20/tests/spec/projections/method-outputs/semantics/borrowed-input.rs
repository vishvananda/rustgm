struct Packet<T>(T);

trait Source<I> {
    type Item;
    fn read(&self) -> Packet<Self::Item>;
}

fn receive<'a, S>(source: S)
where
    S: Source<&'a u8>,
{
    Source::read(&source);
}

fn main() {}
