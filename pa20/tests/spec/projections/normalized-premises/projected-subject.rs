fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
enum Opt<T> {
    No,
    Yes(T),
}
trait Dup: Sized {
    fn dup(&self) -> Self;
}
impl Dup for u8 {
    fn dup(&self) -> Self {
        *self
    }
}
trait Rank: Dup {
    fn rank(&self) -> u8;
}
impl Rank for u8 {
    fn rank(&self) -> u8 {
        *self * 10
    }
}
trait Iter {
    type Item;
    fn next(&mut self) -> Opt<Self::Item>;
}
trait Make<T> {
    fn make(value: T) -> Self;
}
struct Count {
    left: u8,
}
impl Iter for Count {
    type Item = u8;
    fn next(&mut self) -> Opt<u8> {
        if self.left == 0 {
            Opt::No
        } else {
            self.left -= 1;
            Opt::Yes(self.left)
        }
    }
}
impl Dup for Count {
    fn dup(&self) -> Self {
        Count { left: self.left }
    }
}
struct Fuse<I> {
    iter: I,
}
impl<I: Iter> Iter for Fuse<I> {
    type Item = I::Item;
    fn next(&mut self) -> Opt<I::Item> {
        self.iter.next()
    }
}
impl<I: Dup> Dup for Fuse<I> {
    fn dup(&self) -> Self {
        Fuse { iter: self.iter.dup() }
    }
}
// The itertools 0.14 tuple-combination shape: the impl's premise names
// `I::Item`, while the pair's components and the adapter's bound name `A`.
trait HasPair<I>: Sized {
    type Pairs: Make<I> + Iter<Item = Self>;
}
struct Pairs<I: Iter> {
    first: Opt<I::Item>,
    iter: I,
}
impl<I: Iter + Dup> Make<I> for Pairs<Fuse<I>> {
    fn make(iter: I) -> Self {
        Pairs { first: Opt::No, iter: Fuse { iter } }
    }
}
impl<I, A> Iter for Pairs<I>
where
    I: Iter<Item = A> + Dup,
    A: Dup,
{
    type Item = (A, A);
    fn next(&mut self) -> Opt<(A, A)> {
        if let Opt::No = self.first {
            self.first = self.iter.next();
        }
        let Opt::Yes(first) = &self.first else {
            return Opt::No;
        };
        let first = first.dup();
        match self.iter.next() {
            Opt::Yes(second) => Opt::Yes((first, second)),
            Opt::No => Opt::No,
        }
    }
}
impl<I, A> HasPair<I> for (A, A)
where
    I: Iter<Item = A> + Dup,
    I::Item: Dup,
{
    type Pairs = Pairs<Fuse<I>>;
}
fn first_pair<I, A>(iter: I) -> Opt<(A, A)>
where
    I: Iter<Item = A> + Dup,
    (A, A): HasPair<I>,
{
    let mut pairs = <(A, A) as HasPair<I>>::Pairs::make(iter);
    pairs.next()
}
// A function call, a method call and the premise's supertrait.
fn require<T: Dup>(value: &T) -> T {
    value.dup()
}
fn called<I, A>(value: &A) -> A
where
    I: Iter<Item = A>,
    I::Item: Dup,
{
    require::<A>(value)
}
fn method<I, A>(value: &A) -> A
where
    I: Iter<Item = A>,
    <I as Iter>::Item: Dup,
{
    value.dup()
}
fn inherited<I, A>(value: &A) -> u8
where
    I::Item: Rank,
    I: Iter<Item = A>,
{
    require(value).rank() + value.rank()
}
// A nominal type's declared bound, through the adapter's conditional impl.
struct Bounded<T: Iter> {
    inner: T,
}
fn bounded<I, A>(iter: I) -> Bounded<Pairs<I>>
where
    I: Iter<Item = A> + Dup,
    I::Item: Dup,
{
    Bounded { inner: Pairs { first: Opt::No, iter } }
}
fn main() {
    match first_pair(Count { left: 3 }) {
        Opt::Yes((a, b)) => check(a == 2 && b == 1),
        Opt::No => check(false),
    }
    check(called::<Count, u8>(&4) == 4);
    check(method::<Count, u8>(&5) == 5);
    check(inherited::<Count, u8>(&2) == 40);
    let mut pairs = bounded(Count { left: 2 });
    match pairs.inner.next() {
        Opt::Yes((a, b)) => check(a == 1 && b == 0),
        Opt::No => check(false),
    }
}
