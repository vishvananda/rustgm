fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Reader {
    type Item;
    fn first(self) -> Self::Item;
}
struct Pair(u8, u8);
struct Single(u8);
impl<'x> Reader for &'x Pair {
    type Item = &'x u8;
    fn first(self) -> &'x u8 {
        &self.0
    }
}
impl<'x> Reader for &'x Single {
    type Item = &'x u8;
    fn first(self) -> &'x u8 {
        &self.0
    }
}
enum Either<L, R> {
    Left(L),
    Right(R),
}
impl<L, R> Either<L, R> {
    // `&'a L` would need `L: 'a` for every `'a`. The clause owes nothing to
    // its own lifetime; each application forms its inputs instead.
    fn front(&self) -> <&L as Reader>::Item
    where
        for<'a> &'a L: Reader,
        for<'a> &'a R: Reader<Item = <&'a L as Reader>::Item>,
    {
        match self {
            Either::Left(inner) => inner.first(),
            Either::Right(inner) => inner.first(),
        }
    }
}
fn pick<'s, L, R>(left: &'s L, right: &'s R, take_left: bool) -> <&'s L as Reader>::Item
where
    for<'a> &'a L: Reader,
    for<'a> &'a R: Reader<Item = <&'a L as Reader>::Item>,
{
    if take_left { left.first() } else { right.first() }
}
fn main() {
    let left: Either<Pair, Single> = Either::Left(Pair(3, 4));
    let right: Either<Pair, Single> = Either::Right(Single(5));
    check(*left.front() == 3);
    check(*right.front() == 5);
    let (pair, single) = (Pair(6, 1), Single(7));
    check(*pick(&pair, &single, true) == 6);
    check(*pick(&pair, &single, false) == 7);
}
