trait Pred {
    fn test(&self, input: u8) -> bool;
}
// `&F` implements `Fn` whenever `F` does, and a function pointer does.
impl Pred for &fn(u8) -> bool {
    fn test(&self, input: u8) -> bool {
        (**self)(input)
    }
}
impl<F: Fn(u8) -> bool> Pred for F {
    fn test(&self, input: u8) -> bool {
        self(input)
    }
}
fn main() {}
