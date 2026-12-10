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
struct Pair(u8, u16);

#[derive(Copy, Clone, PartialEq, Eq)]
struct Record {
    tag: Tag,
    pair: Pair,
}

fn assert_traits<T: Copy + Clone + PartialEq + Eq>() {}

fn main() {
    assert_traits::<Record>();
    let a = Record {
        tag: Tag,
        pair: Pair(7u8, 42u16),
    };
    let b = a;
    let d = Record {
        tag: Tag,
        pair: Pair(7u8, 99u16),
    };
    check(a == b);
    check(a != d);
    check(b.pair == Pair(7u8, 42u16));
}
