#[derive(Clone, Copy)]
struct Pair(u64, u64);
#[derive(Clone, Copy)]
struct Unit;
#[derive(Clone, Copy)]
enum Flag {
    Off(()),
    On(Unit),
}
#[inline(never)]
fn bounce(f: Flag) -> Flag {
    match f {
        Flag::On(_) => Flag::Off(()),
        Flag::Off(()) => Flag::On(Unit),
    }
}
trait Adjust {
    fn apply(&self, item: Option<Pair>) -> Pair;
}
impl Adjust for Pair {
    fn apply(&self, item: Option<Pair>) -> Pair {
        let p = item.unwrap_or(*self);
        Pair(p.0 + self.1, p.1 + self.0)
    }
}
#[inline(never)]
fn through(f: &dyn Adjust) -> Pair {
    f.apply(None)
}
#[inline(never)]
fn call<F: FnOnce(Pair) -> Pair>(f: F, p: Pair) -> Pair {
    f(p)
}
#[inline(never)]
fn last(x: Option<&[u8]>) -> Option<&[u8]> {
    x.map(|v| &v[1..])
}
#[track_caller]
#[inline(never)]
fn rotate(p: Pair, other: Pair) -> Pair {
    Pair(other.1, p.0)
}
fn main() {
    let s = Pair(13, 6);
    let a = through(&s);
    assert!(matches!(bounce(Flag::On(Unit)), Flag::Off(())));
    let b = call(move |p| rotate(p, s), a);
    assert_eq!((b.0, b.1), (6, 19));
    let f: fn(Pair, Pair) -> Pair = rotate;
    let c = f(s, b);
    assert_eq!((c.0, c.1), (19, 13));
    assert_eq!(last(Some(b"abc")), Some(&b"bc"[..]));
    assert!(last(None).is_none());
    println!("{}", c.0 + c.1);
}
