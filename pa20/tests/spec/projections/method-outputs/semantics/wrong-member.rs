struct Packet<T>(T);

trait Source {
    type Item;
    fn read(&self) -> Packet<Self::Item>;
}

fn receive<S>(source: S)
where
    S: Source,
{
    let _: Packet<u8> = Source::read(&source);
}

fn main() {}
