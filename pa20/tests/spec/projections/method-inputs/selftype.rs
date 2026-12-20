trait Flow: Sized {
    type Item;
}
trait Indexed: Flow {
    fn drive<C: Consumer<Self::Item>>(self, consumer: C) -> C::Result;
}
trait Consumer<T>: Sized {
    type Result;
    fn finish(self) -> Self::Result;
}
fn bridge<I: Indexed, C: Consumer<I::Item>>(_iter: I, consumer: C) -> C::Result {
    consumer.finish()
}
struct Drain<'a, T>(&'a mut T);
impl<T> Flow for Drain<'_, T> {
    type Item = T;
}
impl<T> Indexed for Drain<'_, T> {
    fn drive<C>(self, consumer: C) -> C::Result
    where
        C: Consumer<Self::Item>,
    {
        bridge::<Self, C>(self, consumer)
    }
}
struct Identity;
impl Consumer<u8> for Identity {
    type Result = u16;
    fn finish(self) -> Self::Result {
        42
    }
}
fn main() {
    let mut value = 7u8;
    let _ = 1 / ((Drain(&mut value).drive(Identity) == 42u16) as u8);
}
