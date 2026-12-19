// `G` is fixed as `One<u8>`, whose item is not the `Opt<N>` that the second
// equality requires.
trait Elem {
    type Item;
}

trait Named {}

impl Named for u8 {}

enum Opt<T> {
    No,
    Yes(T),
}

struct One<T>(T);

impl<T> Elem for One<T> {
    type Item = T;
}

fn count<P, G, N>(_groups: P)
where
    P: Elem<Item = G>,
    G: Elem<Item = Opt<N>>,
    N: Named,
{
}

fn main() {
    let _ = (Opt::No::<u8>, Opt::Yes(1u8));
    count(One(One(7u8)));
}
