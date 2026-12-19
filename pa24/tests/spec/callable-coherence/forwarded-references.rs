fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Pred {
    fn test(&mut self, input: u8) -> u8;
}
struct Local;
// `&Local` would need `Local: Fn` and `&mut Local` would need `Local: FnMut`.
// Neither is possible, so neither reference overlaps the callable header.
impl Pred for &Local {
    fn test(&mut self, input: u8) -> u8 {
        input + 1
    }
}
impl Pred for &mut Local {
    fn test(&mut self, input: u8) -> u8 {
        input + 2
    }
}
impl<F: FnMut(u8) -> u8> Pred for F {
    fn test(&mut self, input: u8) -> u8 {
        self(input)
    }
}
fn main() {
    let mut local = Local;
    check((&local).test(1) == 2);
    check((&mut local).test(1) == 3);
    let mut double = |input: u8| input * 2;
    check(double.test(4) == 8);
}
