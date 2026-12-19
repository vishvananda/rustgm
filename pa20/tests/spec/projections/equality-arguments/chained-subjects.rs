// A callee parameter that is the subject of another associated equality is
// fixed by that equality first. `G` comes from `P`'s item, then `N` from
// `G`'s, as in `GroupInfo::new([[None::<&str>]])` over nested arrays.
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

trait Elem {
    type Item;
    fn first(self) -> Self::Item;
}

trait Named {
    fn size(&self) -> u8;
}

impl Named for u8 {
    fn size(&self) -> u8 {
        *self
    }
}

impl Named for &u8 {
    fn size(&self) -> u8 {
        **self
    }
}

struct One<T>(T);

impl<T> Elem for One<T> {
    type Item = T;
    fn first(self) -> T {
        self.0
    }
}

struct Pair<T>(T, T);

impl<T> Elem for Pair<T> {
    type Item = T;
    fn first(self) -> T {
        self.0
    }
}

fn count<P, G, N>(groups: P) -> u8
where
    P: Elem<Item = G>,
    G: Elem<Item = Opt<N>>,
    N: Named,
{
    match groups.first().first() {
        Opt::Yes(name) => name.size(),
        Opt::No => 0,
    }
}

// The clauses can name the later parameters first.
fn reversed<P, G, N>(groups: P) -> u8
where
    N: Named,
    G: Elem<Item = Opt<N>>,
    P: Elem<Item = G>,
{
    count(groups)
}

// Three equalities, each fixing the next subject.
fn deep<A, B, C, D>(value: A) -> u8
where
    A: Elem<Item = B>,
    B: Elem<Item = C>,
    C: Elem<Item = D>,
    D: Named,
{
    value.first().first().first().size()
}

struct Info(u8);

impl Info {
    fn new<P, G, N>(groups: P) -> Info
    where
        P: Elem<Item = G>,
        G: Elem<Item = Opt<N>>,
        N: Named,
    {
        Info(count(groups))
    }
}

fn main() {
    check(count(One(One(Opt::No::<u8>))) == 0);
    check(count(One(Pair(Opt::Yes(7u8), Opt::No))) == 7);
    let seven = 7u8;
    check(count(Pair(One(Opt::Yes(&seven)), One(Opt::No))) == 7);
    check(reversed(One(One(Opt::Yes(4u8)))) == 4);
    check(deep(One(One(One(5u8)))) == 5);
    check(Info::new(Pair(One(Opt::Yes(3u8)), One(Opt::No))).0 == 3);
}
