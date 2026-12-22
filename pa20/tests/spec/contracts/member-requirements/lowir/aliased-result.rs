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
type Extract<P> = <P as Unpack>::Value;

trait Source {
    type Item;
    fn read(self, packet: Packet<Self::Item>) -> Extract<Packet<Self::Item>>
    where
        Self: Reader,
        Packet<Self::Item>: Unpack;
}
trait Reader: Source {}

impl<T> Source for (T,) {
    type Item = T;
    fn read(self, packet: Packet<Self::Item>) -> Extract<Packet<Self::Item>>
    where
        Self: Reader,
        Packet<Self::Item>: Unpack,
    {
        packet.unpack()
    }
}
impl<T> Reader for (T,) {}

fn main() {
    let n = (3u8,).read(Packet(7));
    let _ = 1 / ((n == 7) as u8);
}
