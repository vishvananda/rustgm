trait Pred {
    fn test(&mut self, input: u8) -> bool;
}
// A function pointer implements every call trait for its own signature.
impl Pred for fn(u8) -> bool {
    fn test(&mut self, input: u8) -> bool {
        (*self)(input)
    }
}
impl<F: FnMut(u8) -> bool> Pred for F {
    fn test(&mut self, input: u8) -> bool {
        self(input)
    }
}
fn main() {}
