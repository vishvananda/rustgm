trait Slot {
    type Out: ?Sized;
}
struct Holder<T>(T);

trait Make {
    type Result;
}
impl<T: Slot> Make for Holder<T> {
    type Result = (T::Out, u16);
}

fn main() {}
