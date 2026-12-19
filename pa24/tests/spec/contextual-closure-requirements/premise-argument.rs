// The caller's premise accepts only `&'a Pair`, so the closure's input must
// equal `'a`. The closure forwards that requirement to the caller, whose
// inference region for the input can satisfy it.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Wrap<T>(T);

impl<T> Wrap<T> {
    fn map<U, F: FnOnce(T) -> U>(self, f: F) -> Wrap<U> {
        Wrap(f(self.0))
    }
}

struct Pair(u32, u32);

trait Make<T> {
    fn make(t: T) -> Self;
}

struct Sum(u32);

impl<'x> Make<&'x Pair> for Sum {
    fn make(t: &'x Pair) -> Self {
        Sum(t.0 + t.1)
    }
}

fn build<'a, A: Make<&'a Pair>>(x: &'a Pair) -> A {
    Wrap(x).map(|p| A::make(p)).0
}

fn main() {
    let x = Pair(3, 4);
    let sum: Sum = build(&x);
    check(sum.0 == 7);
}
