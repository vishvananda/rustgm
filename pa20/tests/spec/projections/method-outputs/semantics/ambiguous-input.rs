struct Packet<T>(T);

trait Source<I> {
    type Item;
    fn read(&self) -> Packet<Self::Item>;
}

fn receive<S>(source: S)
where
    S: Source<u8> + Source<u16>,
{
    Source::read(&source);
}

fn main() {}
