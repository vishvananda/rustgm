fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
enum Slot<T> {
    Full(T),
    Empty,
}
trait Get {
    type Out: ?Sized;
    fn first(&self) -> &Self::Out;
    fn repeat<const N: usize>(&self) -> Slot<[Self::Out; N]>
    where
        Self::Out: Copy + Sized,
    {
        Slot::Full([*self.first(); N])
    }
}
struct Wrap<T>(T);
struct Pair<G: Get>
where
    G::Out: Sized,
{
    items: Wrap<[G::Out; 2]>,
}
struct Byte(u8);
impl Get for Byte {
    type Out = u8;
    fn first(&self) -> &u8 {
        &self.0
    }
}
fn pair<G: Get>(a: G::Out, b: G::Out) -> Pair<G>
where
    G::Out: Sized,
{
    let items: Wrap<[G::Out; 2]> = Wrap([a, b]);
    Pair { items }
}
fn main() {
    match Byte(7).repeat::<3>() {
        Slot::Full(values) => check(values[2] == 7),
        Slot::Empty => check(false),
    }
    let empty: Slot<[u8; 1]> = Slot::Empty;
    match empty {
        Slot::Full(_) => check(false),
        Slot::Empty => {}
    }
    let both = pair::<Byte>(4, 5);
    check(both.items.0[1] == 5);
}
