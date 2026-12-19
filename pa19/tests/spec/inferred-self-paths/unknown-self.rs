// Nothing decides Self, so the call's trait goal stays ambiguous.
trait Make {
    fn make() -> Self;
}
impl Make for u8 {
    fn make() -> Self {
        7
    }
}
fn main() {
    let _x = <_>::make();
}
