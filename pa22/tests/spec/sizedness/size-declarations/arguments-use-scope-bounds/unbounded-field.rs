trait Get {
    type Out: ?Sized;
}
struct Wrap<T>(T);
struct Pair<G: Get> {
    items: Wrap<[G::Out; 2]>,
}
fn main() {}
