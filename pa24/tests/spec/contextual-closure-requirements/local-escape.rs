// The closure's requirement reaches the caller, where the borrowed local `y`
// dies before the result is read.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Wrap<T>(T);

impl<T> Wrap<T> {
    fn map<U, F: FnOnce(T) -> U>(self, f: F) -> Wrap<U> {
        Wrap(f(self.0))
    }
}

struct Pair(u32, u32);

fn main() {
    let r;
    {
        let y = Pair(3, 4);
        r = Wrap(&y).map(|p| &p.1);
    }
    check(*r.0 == 4);
}
