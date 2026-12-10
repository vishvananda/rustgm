fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

#[derive(Clone, PartialEq, Eq)]
struct NonCopy(u16);

#[derive(Clone, PartialEq, Eq)]
struct Wrapper {
    inner: NonCopy,
    flag: bool,
}

fn assert_clone_eq<T: Clone + Eq>() {}

fn main() {
    assert_clone_eq::<Wrapper>();
    let a = Wrapper {
        inner: NonCopy(10),
        flag: true,
    };
    let b = Wrapper {
        inner: NonCopy(10),
        flag: true,
    };
    let c = Wrapper {
        inner: NonCopy(11),
        flag: true,
    };
    check(a == b);
    check(a != c);
}
