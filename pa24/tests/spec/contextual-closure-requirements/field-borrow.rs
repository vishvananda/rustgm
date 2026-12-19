// The closure's input takes its lifetime from the caller's inference, and its
// result names the caller's `'a`. The body requires the input to outlive
// `'a`, which only the caller can prove, so the caller proves it.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Wrap<T>(T);

impl<T> Wrap<T> {
    fn map<U, F: FnOnce(T) -> U>(self, f: F) -> Wrap<U> {
        Wrap(f(self.0))
    }
}

struct Pair(u32, u32);

fn second<'a>(x: &'a Pair) -> Wrap<&'a u32> {
    Wrap(x).map(|p| &p.1)
}

fn main() {
    let x = Pair(3, 4);
    check(*second(&x).0 == 4 && x.0 == 3);
}
