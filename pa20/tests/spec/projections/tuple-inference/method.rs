// A later method requires a particular alignment. Both spellings of
// Align still satisfy the bound on select, so that bound alone cannot choose.
trait Alignment {}
struct Aligned;
struct Unaligned;
impl Alignment for Aligned {}
impl Alignment for Unaligned {}

trait Invariants {
    type Owner;
    type Align: Alignment;
    type State;
}
impl<O, A: Alignment, S> Invariants for (O, A, S) {
    type Owner = O;
    type Align = A;
    type State = S;
}

enum Maybe<T> {
    Yes(T),
    Empty,
}

struct Ptr<'a, T, I: Invariants>(&'a T, Maybe<I>);

impl<'a, T, I: Invariants> Ptr<'a, T, I> {
    fn select<A: Alignment>(self) -> Ptr<'a, T, (I::Owner, A, I::State)> {
        Ptr(self.0, Maybe::Empty)
    }
}

impl<'a, T, I: Invariants<Align = Aligned, State = bool>> Ptr<'a, T, I> {
    fn read(self) -> &'a T {
        self.0
    }
}

fn read<T>(r: &T) -> &T {
    let p: Ptr<'_, T, (u8, Unaligned, bool)> = Ptr(r, Maybe::Empty);
    let q = p.select();
    q.read()
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

fn main() {
    let n = 13u8;
    check(*read(&n) == 13);
}
