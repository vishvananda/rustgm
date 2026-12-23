trait Slot {
    type Out: ?Sized;
}

trait Make {
    type Result<X: Slot<Out = u8>>: Copy;
}
impl Make for u16 {
    type Result<X: Slot<Out = u8>> = (X::Out, u16);
}
impl Slot for u8 {
    type Out = u8;
}
fn main() {
    let pair: <u16 as Make>::Result<u8> = (7, 300);
    let again = pair;
    let _ = 1 / ((pair.0 == 7 && again.1 == 300) as u8);
}
