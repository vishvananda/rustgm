struct Packet<T>(T);
trait Unpack {
    type Value;
    fn unpack(self) -> Self::Value;
}
impl<T> Unpack for Packet<T> {
    type Value = T;
    fn unpack(self) -> T {
        self.0
    }
}

trait Source {
    type Item;
    fn read(self, packet: Packet<Self::Item>) -> <Packet<Self::Item> as Unpack>::Value
    where
        Self: Reader,
        Packet<Self::Item>: Unpack;
}
trait Reader: Source {}

impl<T> Source for (T,) {
    type Item = T;
    fn read(self, packet: Packet<Self::Item>) -> <Packet<Self::Item> as Unpack>::Value
    where
        Self: Reader,
        Packet<Self::Item>: Unpack,
    {
        let wrong: Packet<T> = packet;
        wrong.unpack()
    }
}

fn main() {}
