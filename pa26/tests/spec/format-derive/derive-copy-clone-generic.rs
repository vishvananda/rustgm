fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

#[derive(Copy, Clone, PartialEq, Eq)]
struct Tag;

#[derive(Copy, Clone, PartialEq, Eq)]
struct Pair<T, U>(T, U);

#[derive(Copy, Clone, PartialEq, Eq)]
struct Record<T> {
    tag: Tag,
    pair: Pair<T, u16>,
}

fn assert_copy_eq<T: Copy + Eq>() {}

fn main() {
    assert_copy_eq::<Record<u8>>();
    let a = Record {
        tag: Tag,
        pair: Pair(7u8, 42u16),
    };
    let b = a;
    let c = a.clone();
    let d = Record {
        tag: Tag,
        pair: Pair(7u8, 99u16),
    };
    check(a == b);
    check(b == c);
    check(a != d);
}
