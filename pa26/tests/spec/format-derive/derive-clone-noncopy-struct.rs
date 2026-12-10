fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

struct Manual(u16);

impl Clone for Manual {
    fn clone(&self) -> Self {
        Manual(self.0 + 1)
    }
}

impl PartialEq for Manual {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for Manual {}

#[derive(Clone, PartialEq, Eq)]
struct Wrapper<T> {
    inner: T,
    flag: bool,
}

fn main() {
    let a = Wrapper {
        inner: Manual(10),
        flag: true,
    };
    let b = a.clone();
    check(b.inner.0 == 11);
    check(a != b);
    check(b == Wrapper { inner: Manual(11), flag: true });
}
