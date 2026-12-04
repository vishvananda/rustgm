#[derive(Clone, Copy)]
struct W<T>(T);
trait Tr {
    type Out;
    fn out(self) -> Self::Out;
}
impl Tr for W<u8> {
    type Out = u16;
    fn out(self) -> u16 {
        self.0 as u16 + 1
    }
}
impl Tr for W<u32> {
    type Out = u64;
    fn out(self) -> u64 {
        self.0 as u64 + 2
    }
}
fn pick<T>(a: T, _b: T) -> T {
    a
}
// Both results are pending projections, but of different inputs: they are
// not congruent, and the later `u8` and `u32` make them `u16` and `u64`.
fn main() {
    let first = W(0);
    let second = W(0);
    let _r = pick(first.out(), second.out());
    let _first: W<u8> = first;
    let _second: W<u32> = second;
}
