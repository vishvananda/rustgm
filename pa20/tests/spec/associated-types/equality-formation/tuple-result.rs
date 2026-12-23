trait Slot {
    type Out: ?Sized;
}
struct Holder<T>(T);

trait Make {
    type Result: Copy;
    fn make(self) -> Self::Result;
}
impl<T: Slot<Out = u8>> Make for Holder<T> {
    type Result = (T::Out, u16);
    fn make(self) -> (T::Out, u16) {
        (7, 300)
    }
}
impl Slot for u8 {
    type Out = u8;
}
fn main() {
    let pair = Holder(1u8).make();
    let again = pair;
    let _ = 1 / ((pair.0 == 7 && again.1 == 300) as u8);
}
