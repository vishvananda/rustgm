struct Packet<T>(T);

trait Source {
    type Item;
    fn read(&self) -> Packet<Self::Item>;
}

fn receive<S>(source: S)
where
    S: Source,
{
    let _: Packet<S::Item> = Source::read(&source);
}

fn main() {}
